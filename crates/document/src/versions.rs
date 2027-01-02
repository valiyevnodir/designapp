//! Version history: how earlier states of a document are stored.
//!
//! A state is the document's editable data (the same JSON as in the working
//! file) cut into pieces of about 1 KB. Every piece is named by its content
//! (`Key`) and kept once, so a state that differs in one object shares all
//! its other pieces with the states before it. A piece names the pieces
//! inside it:
//!
//! - `{"~": key}`: the value is that piece;
//! - `{"~a": [keys]}`: a long list; each piece is a part of it (or, in very
//!   long ones, again a `~a`);
//! - `{"~s": [keys]}`: a long text, the same way.
//!
//! Where lists and texts are cut depends only on what stands there, so after
//! something is put in, the parts behind it are cut as before.
//!
//! In the file (see `pdf.rs`), the pieces lie in packs: compressed streams,
//! one more with every save, each naming the pack before it. Unpacked, a pack
//! is text: the first line is a `Head`, every other line a key and its piece.

use crate::image::{OpenFile, Span};
use crate::model::{DocFont, Document};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::io::{Read, Write};
use std::sync::Arc;

/// Names a piece: the FNV-1a sum (128 bits) of its bytes.
pub type Key = u128;

/// An object this long becomes a piece of its own.
const OBJECT: usize = 400;
/// A list or text longer than this is cut.
const LIST: usize = 1200;
const TEXT: usize = 2000;
/// The parts are at least and at most this long.
const PART: std::ops::Range<usize> = 500..4000;
/// More parts than this are listed in pieces of their own.
const KEYS: usize = 32;
/// A pack written anew holds about this much (unpacked).
const PACK: usize = 1 << 20;
/// Unpacked packs kept in memory for reading (bytes).
const OPEN: usize = 32 << 20;

fn key_of(bytes: &[u8]) -> Key {
    bytes.iter().fold(0x6c62_272e_07bb_0142_62b8_2175_6295_c58d, |h, &b| (h ^ b as u128).wrapping_mul(0x0000_0000_0100_0000_0000_0000_0000_013B))
}

fn hex(key: Key) -> String {
    format!("{key:032x}")
}

fn from_hex(text: &str) -> Option<Key> {
    (text.len() == 32).then(|| Key::from_str_radix(text, 16).ok())?
}

/// The key a stored value refers to (`{"~": key}`).
fn reference(v: &Value) -> Option<Key> {
    from_hex(v.as_object().filter(|m| m.len() == 1)?.get("~")?.as_str()?)
}

/// A stored state: the document's data, and what else of the file it needs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    #[serde(rename = "state", with = "hex_key")]
    pub root: Key,
    /// A list of the pictures' keys.
    #[serde(with = "hex_key")]
    pub pictures: Key,
    /// A list of the fonts (`DocFont`).
    #[serde(with = "hex_key")]
    pub fonts: Key,
}

mod hex_key {
    use serde::{Deserialize, Deserializer, Serializer};
    pub fn serialize<S: Serializer>(key: &super::Key, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&super::hex(*key))
    }
    pub fn deserialize<'d, D: Deserializer<'d>>(d: D) -> Result<super::Key, D::Error> {
        let text = String::deserialize(d)?;
        super::from_hex(&text).ok_or_else(|| serde::de::Error::custom("not a key"))
    }
}

/// The versions a file's packs list (oldest pack first): a later entry
/// counts, and deleted ones are left out.
pub fn listed(heads: &[Head]) -> BTreeMap<u64, crate::history::Version> {
    let mut all = BTreeMap::new();
    for h in heads {
        h.gone.iter().for_each(|id| {
            all.remove(id);
        });
        all.extend(h.versions.iter().map(|v| (v.id, v.clone())));
    }
    all
}

/// The first line of a pack.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Head {
    /// The version the file's document is.
    pub at: u64,
    /// Versions added, or changed (a new name): the newest pack counts.
    pub versions: Vec<crate::history::Version>,
    /// Versions deleted since (before those above were added).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gone: Vec<u64>,
}

/// Where a pack's compressed bytes are.
#[derive(Debug, Clone)]
pub enum PackBytes {
    Memory(Arc<Vec<u8>>),
    InFile(Arc<OpenFile>, Span),
}

impl PackBytes {
    /// About how much room it takes in the file.
    pub fn len(&self) -> u64 {
        match self {
            PackBytes::Memory(b) => b.len() as u64,
            PackBytes::InFile(_, s) => s.len,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn text(&self) -> Option<String> {
        let read;
        let packed: &[u8] = match self {
            PackBytes::Memory(b) => b,
            PackBytes::InFile(f, s) => {
                read = f.read(*s).ok()?;
                &read
            }
        };
        let mut text = String::new();
        flate2::read::ZlibDecoder::new(packed).read_to_string(&mut text).ok()?;
        Some(text)
    }
}

/// A pack found in a file.
#[derive(Debug, Clone)]
pub struct Found {
    pub bytes: PackBytes,
}

/// The history a file holds, as found when opening it.
#[derive(Debug, Clone, Default)]
pub struct InFile {
    /// Oldest first.
    pub packs: Vec<Found>,
    /// Nothing is added to it at the moment (the switch is off).
    pub paused: bool,
    /// Nothing is thinned out, however old.
    pub keep_all: bool,
    /// The font files only earlier versions use.
    pub fonts: BTreeMap<String, crate::fonts::FontBytes>,
}

/// What a save writes of the history.
#[derive(Debug, Clone, Default)]
pub struct Carry {
    /// New packs, compressed, oldest first.
    pub packs: Vec<Vec<u8>>,
    /// The pictures and fonts that earlier versions need (all of them when
    /// the file is written whole).
    pub pictures: Vec<String>,
    pub fonts: Vec<DocFont>,
    pub paused: bool,
    /// Nothing is thinned out, however old.
    pub keep_all: bool,
}

#[derive(Debug, Clone, Copy)]
struct Place {
    pack: u32,
    from: u32,
    len: u32,
}

/// All pieces: those in packs, and new ones not written yet.
#[derive(Debug, Default)]
pub struct Pieces {
    packs: Vec<PackBytes>,
    places: HashMap<Key, Place>,
    fresh: HashMap<Key, String>,
    /// In the order they were made.
    order: Vec<Key>,
    open: VecDeque<(u32, Arc<String>)>,
}

impl Pieces {
    /// Reads the packs of a file (oldest first): the pieces' places, and the
    /// versions listed in them. None: a pack is damaged.
    pub fn read(found: &[Found]) -> Option<(Pieces, Vec<Head>)> {
        let mut pieces = Pieces::default();
        let mut heads = Vec::new();
        for f in found {
            heads.push(pieces.add_pack(f.bytes.clone())?);
        }
        Some((pieces, heads))
    }

    fn add_pack(&mut self, bytes: PackBytes) -> Option<Head> {
        let text = bytes.text()?;
        let pack = self.packs.len() as u32;
        let mut lines = text.split_inclusive('\n');
        let first = lines.next()?;
        let head: Head = serde_json::from_str(first).ok()?;
        let mut at = first.len();
        for line in lines {
            let key = from_hex(line.get(..32)?)?;
            let place = Place { pack, from: at as u32 + 33, len: (line.trim_end_matches('\n').len().checked_sub(33)?) as u32 };
            self.places.insert(key, place);
            at += line.len();
        }
        self.packs.push(bytes);
        self.keep_open(pack, Arc::new(text));
        Some(head)
    }

    fn keep_open(&mut self, pack: u32, text: Arc<String>) {
        self.open.push_back((pack, text));
        let mut size: usize = self.open.iter().map(|(_, t)| t.len()).sum();
        while size > OPEN && self.open.len() > 1 {
            size -= self.open.pop_front().map_or(0, |(_, t)| t.len());
        }
    }

    /// Are there pieces in packs (which a file written now may not have)?
    pub fn has_packs(&self) -> bool {
        !self.packs.is_empty()
    }

    /// Reads all packs into memory: the file is about to lose them.
    pub fn into_memory(&mut self) {
        for pack in &mut self.packs {
            if let PackBytes::InFile(f, span) = pack {
                if let Ok(bytes) = f.read(*span) {
                    *pack = PackBytes::Memory(Arc::new(bytes));
                }
            }
        }
    }

    /// How much room the packs take in the file.
    pub fn bytes_in_file(&self) -> u64 {
        self.packs.iter().map(PackBytes::len).sum()
    }

    fn raw(&mut self, key: Key) -> Option<String> {
        if let Some(text) = self.fresh.get(&key) {
            return Some(text.clone());
        }
        let place = *self.places.get(&key)?;
        let text = match self.open.iter().find(|(p, _)| *p == place.pack) {
            Some((_, t)) => t.clone(),
            None => {
                let t = Arc::new(self.packs[place.pack as usize].text()?);
                self.keep_open(place.pack, t.clone());
                t
            }
        };
        let from = place.from as usize;
        let raw = text.get(from..from + place.len as usize)?;
        // Checked like a picture: only exactly what was written is used.
        (key_of(raw.as_bytes()) == key).then(|| raw.to_string())
    }

    fn add(&mut self, text: String) -> Key {
        let key = key_of(text.as_bytes());
        if !self.places.contains_key(&key) && !self.fresh.contains_key(&key) {
            self.fresh.insert(key, text);
            self.order.push(key);
        }
        key
    }

    /// Stores a document (as it is saved: `Document::saved_form`), and reads
    /// it back to be sure. None: it did not come back the same.
    pub fn put(&mut self, doc: &Document) -> Option<State> {
        let value = serde_json::to_value(doc).ok()?;
        let pictures = serde_json::to_value(crate::image::used_images(doc)).ok()?;
        let fonts = serde_json::to_value(&doc.fonts).ok()?;
        let root = self.put_value(value.clone());
        let state = State { root, pictures: self.put_value(pictures), fonts: self.put_value(fonts) };
        (self.value(root)? == value).then_some(state)
    }

    fn put_value(&mut self, value: Value) -> Key {
        let value = self.cut(value);
        match reference(&value) {
            Some(key) => key,
            None => self.add(value.to_string()),
        }
    }

    /// The value with everything long in it stored as pieces.
    fn cut(&mut self, value: Value) -> Value {
        match value {
            Value::Object(map) => {
                let map: serde_json::Map<String, Value> = map.into_iter().map(|(k, v)| (k, self.cut(v))).collect();
                let value = Value::Object(map);
                let text = value.to_string();
                if text.len() < OBJECT {
                    return value;
                }
                serde_json::json!({ "~": hex(self.add(text)) })
            }
            Value::Array(list) => {
                let list: Vec<Value> = list.into_iter().map(|v| self.cut(v)).collect();
                let texts: Vec<String> = list.iter().map(Value::to_string).collect();
                if texts.iter().map(|t| t.len() + 1).sum::<usize>() < LIST {
                    return Value::Array(list);
                }
                let (mut keys, mut part) = (Vec::new(), String::from("["));
                for text in &texts {
                    if part.len() > 1 {
                        part.push(',');
                    }
                    part.push_str(text);
                    if part.len() >= PART.end || (part.len() >= PART.start && key_of(text.as_bytes()).is_multiple_of(4)) {
                        part.push(']');
                        keys.push(self.add(std::mem::replace(&mut part, String::from("["))));
                    }
                }
                if part.len() > 1 {
                    part.push(']');
                    keys.push(self.add(part));
                }
                self.list_keys("~a", keys)
            }
            Value::String(text) if text.len() >= TEXT => {
                let (mut keys, mut from) = (Vec::new(), 0);
                for (at, c) in text.char_indices() {
                    let end = at + c.len_utf8();
                    let long = end - from;
                    let cut = c.is_whitespace() && long >= PART.start && key_of(&text.as_bytes()[at.saturating_sub(12)..end]).is_multiple_of(32);
                    if cut || long >= PART.end {
                        keys.push(self.add(Value::from(&text[from..end]).to_string()));
                        from = end;
                    }
                }
                if from < text.len() {
                    keys.push(self.add(Value::from(&text[from..]).to_string()));
                }
                self.list_keys("~s", keys)
            }
            other => other,
        }
    }

    fn list_keys(&mut self, kind: &str, mut keys: Vec<Key>) -> Value {
        let list = |keys: &[Key]| serde_json::json!({ kind: keys.iter().map(|k| hex(*k)).collect::<Vec<_>>() });
        while keys.len() > KEYS {
            let (mut above, mut from) = (Vec::new(), 0);
            for (i, key) in keys.iter().enumerate() {
                let n = i + 1 - from;
                if n >= 2 * KEYS || (n >= KEYS / 4 && key.is_multiple_of(8)) {
                    above.push(self.add(list(&keys[from..=i]).to_string()));
                    from = i + 1;
                }
            }
            if from < keys.len() {
                above.push(self.add(list(&keys[from..]).to_string()));
            }
            keys = above;
        }
        list(&keys)
    }

    /// The whole value of a piece.
    pub fn value(&mut self, key: Key) -> Option<Value> {
        let piece = serde_json::from_str(&self.raw(key)?).ok()?;
        self.join(piece)
    }

    fn join(&mut self, value: Value) -> Option<Value> {
        match value {
            Value::Object(map) => {
                if map.len() == 1 {
                    let (name, inner) = map.iter().next()?;
                    match name.as_str() {
                        "~" => return self.value(from_hex(inner.as_str()?)?),
                        "~a" => {
                            let mut all = Vec::new();
                            for key in inner.as_array()? {
                                all.append(self.value(from_hex(key.as_str()?)?)?.as_array_mut()?);
                            }
                            return Some(Value::Array(all));
                        }
                        "~s" => {
                            let mut all = String::new();
                            for key in inner.as_array()? {
                                all.push_str(self.value(from_hex(key.as_str()?)?)?.as_str()?);
                            }
                            return Some(Value::String(all));
                        }
                        _ => {}
                    }
                }
                map.into_iter().map(|(k, v)| Some((k, self.join(v)?))).collect::<Option<serde_json::Map<_, _>>>().map(Value::Object)
            }
            Value::Array(list) => list.into_iter().map(|v| self.join(v)).collect::<Option<Vec<_>>>().map(Value::Array),
            other => Some(other),
        }
    }

    /// The document as it was (without the bytes of pictures and fonts).
    pub fn document(&mut self, state: &State) -> Option<Document> {
        crate::load::document_from_value(self.value(state.root)?).ok()
    }

    /// The pictures and fonts these states use, each once.
    pub fn needs<'a>(&mut self, states: impl Iterator<Item = &'a State>) -> Option<(Vec<String>, Vec<DocFont>)> {
        let (mut seen, mut pictures, mut fonts) = (HashSet::new(), Vec::<String>::new(), Vec::<DocFont>::new());
        let mut known = HashSet::new();
        for s in states {
            if seen.insert(s.pictures) {
                let list: Vec<String> = serde_json::from_value(self.value(s.pictures)?).ok()?;
                pictures.extend(list.into_iter().filter(|k| known.insert(k.clone())));
            }
            if seen.insert(s.fonts) {
                let list: Vec<DocFont> = serde_json::from_value(self.value(s.fonts)?).ok()?;
                fonts.extend(list.into_iter().filter(|f| known.insert(f.key.clone())));
            }
        }
        Some((pictures, fonts))
    }

    /// A pack with the new pieces and these versions, compressed. The pieces
    /// count as new until `written`.
    pub fn new_pack(&self, head: &Head) -> Vec<u8> {
        let mut text = serde_json::to_string(head).unwrap_or_default();
        text.push('\n');
        for key in &self.order {
            text.push_str(&hex(*key));
            text.push(' ');
            text.push_str(&self.fresh[key]);
            text.push('\n');
        }
        packed(&text)
    }

    /// A pack made by `new_pack` is safely in the file: from now on its
    /// pieces are read from there.
    pub fn written(&mut self, pack: PackBytes) -> bool {
        let done = self.add_pack(pack).is_some();
        if done {
            let places = &self.places;
            self.fresh.retain(|k, _| !places.contains_key(k));
            let fresh = &self.fresh;
            self.order.retain(|k| fresh.contains_key(k));
        }
        done
    }

    /// Everything these versions need in new packs (for a file written
    /// whole), oldest first; what none of them needs is left out. None: a
    /// piece could not be read.
    pub fn all_packs(&mut self, head: &Head) -> Option<Vec<Vec<u8>>> {
        let (mut seen, mut packs) = (HashSet::new(), Vec::new());
        let mut text = String::new();
        let mut waiting: Vec<Key> = Vec::new();
        for v in &head.versions {
            let s = v.state.as_ref()?;
            waiting.extend([s.root, s.pictures, s.fonts]);
            while let Some(key) = waiting.pop() {
                if !seen.insert(key) {
                    continue;
                }
                let raw = self.raw(key)?;
                inner_keys(&serde_json::from_str(&raw).ok()?, &mut waiting);
                text.push_str(&hex(key));
                text.push(' ');
                text.push_str(&raw);
                text.push('\n');
                if text.len() >= PACK {
                    let empty = Head { at: head.at, versions: Vec::new(), gone: Vec::new() };
                    packs.push(packed(&format!("{}\n{text}", serde_json::to_string(&empty).ok()?)));
                    text.clear();
                }
            }
        }
        packs.push(packed(&format!("{}\n{text}", serde_json::to_string(head).ok()?)));
        Some(packs)
    }
}

fn inner_keys(v: &Value, out: &mut Vec<Key>) {
    match v {
        Value::Object(map) => {
            for (name, inner) in map {
                match (name.as_str(), inner) {
                    ("~", Value::String(k)) => out.extend(from_hex(k)),
                    ("~a" | "~s", Value::Array(keys)) => out.extend(keys.iter().filter_map(|k| from_hex(k.as_str()?))),
                    _ => inner_keys(inner, out),
                }
            }
        }
        Value::Array(list) => list.iter().for_each(|v| inner_keys(v, out)),
        _ => {}
    }
}

fn packed(text: &str) -> Vec<u8> {
    let mut out = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    // (Writing into memory cannot fail.)
    let _ = out.write_all(text.as_bytes());
    out.finish().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::{History, Version};

    fn long_text(paragraphs: usize) -> Document {
        let mut doc = crate::text::sample_document();
        for page in &mut doc.pages {
            page.objects.iter_mut().for_each(|o| {
                if let crate::model::ObjectKind::Text(t) = &mut o.kind {
                    let style = t.story.runs[0].style.clone();
                    let text: String = (0..paragraphs).map(|i| format!("Абзац {i} «{}» 漢字.\n", i * 7919 % 1000)).collect();
                    t.story = t.story.replace(0..0, &text, &style);
                }
            });
        }
        doc
    }

    #[test]
    fn a_document_comes_back_the_same_and_a_small_change_is_small() {
        let mut doc = long_text(5000);
        crate::layout::relayout(&mut doc);
        let mut pieces = Pieces::default();
        let first = pieces.put(&doc).unwrap();
        let count = pieces.order.len();
        let mut changed = doc.clone();
        for o in &mut changed.pages[0].objects {
            if let crate::model::ObjectKind::Text(t) = &mut o.kind {
                let style = t.story.runs[0].style.clone();
                let at = t.story.text.char_indices().nth(40_000).unwrap().0;
                t.story = t.story.replace(at..at, "new ", &style);
                break;
            }
        }
        let second = pieces.put(&changed).unwrap();
        let more = pieces.order.len() - count;
        assert!(count > 50 && more < 16, "{count} pieces, then {more} more");
        for (state, doc) in [(&first, &doc), (&second, &changed)] {
            let back = pieces.document(state).unwrap();
            assert_eq!(serde_json::to_value(&back).unwrap(), serde_json::to_value(doc).unwrap());
        }
    }

    #[test]
    fn packs_are_read_back_and_written_anew_with_only_what_is_needed() {
        let mut pieces = Pieces::default();
        let mut versions = Vec::new();
        let mut packs = Vec::new();
        for id in 1..=4u64 {
            let state = pieces.put(&long_text(300 * id as usize)).unwrap();
            let v = Version { id, from: (id > 1).then(|| id - 1), time: id, what: Default::default(), canvas: None, name: None, dot: None, state: Some(state) };
            let pack = Arc::new(pieces.new_pack(&Head { at: id, versions: vec![v.clone()], gone: Vec::new() }));
            versions.push(v);
            packs.push(Found { bytes: PackBytes::Memory(pack.clone()) });
            assert!(pieces.written(PackBytes::Memory(pack)));
            assert!(pieces.order.is_empty() && pieces.fresh.is_empty());
        }
        let (mut again, heads) = Pieces::read(&packs).unwrap();
        assert_eq!(heads.iter().flat_map(|h| h.versions.clone()).collect::<Vec<_>>(), versions);
        let same = |pieces: &mut Pieces, v: &Version| {
            let doc = pieces.document(v.state.as_ref().unwrap()).unwrap();
            assert_eq!(serde_json::to_value(&doc).unwrap(), serde_json::to_value(long_text(300 * v.id as usize)).unwrap());
        };
        versions.iter().for_each(|v| same(&mut again, v));
        // Two of them written anew: the others' pieces go.
        let kept = vec![versions[0].clone(), versions[3].clone()];
        let anew = again.all_packs(&Head { at: 4, versions: kept.clone(), gone: Vec::new() }).unwrap();
        let found: Vec<Found> = anew.into_iter().map(|b| Found { bytes: PackBytes::Memory(Arc::new(b)) }).collect();
        let (mut fewer, heads) = Pieces::read(&found).unwrap();
        assert_eq!(heads.last().unwrap().versions, kept);
        kept.iter().for_each(|v| same(&mut fewer, v));
        assert!(fewer.places.len() < again.places.len());
        // A damaged pack is noticed.
        let PackBytes::Memory(b) = &packs[1].bytes else { unreachable!() };
        let mut bad = b.to_vec();
        let n = bad.len();
        bad.truncate(n / 2);
        packs[1].bytes = PackBytes::Memory(Arc::new(bad));
        assert!(Pieces::read(&packs).is_none());
    }

    #[test]
    fn a_history_goes_on_after_reading_it() {
        let v = |id, from| Version { id, from, time: 5, what: Default::default(), canvas: None, name: None, dot: None, state: None };
        let h = History::from_file(vec![v(1, None), v(2, Some(1))], Some(1), 2);
        assert_eq!((h.here(), h.versions().len()), (1, 2));
        // Changed while the history was off: a new version.
        let h = History::from_file(vec![v(1, None), v(2, Some(1))], None, 2);
        assert_eq!((h.here(), h.versions()[&3].from), (3, Some(2)));
    }
}
