//! Named text styles (Step 19c): paragraph styles that hold a whole look
//! (letters and paragraph settings), each "based on" another one, so a
//! change to a style flows into every style built on it.
//!
//! The text itself always keeps its full look (`CharStyle` per run,
//! `ParagraphStyle` per paragraph); a paragraph only NAMES its style
//! (`ParagraphStyle::style`, None = Normal). So layout, screen and PDF never
//! need the styles, and a paragraph's own changes ("+") are simply the
//! places where its look differs from its style's look.
//!
//! A style stores only what it sets itself (`settings`); the rest comes from
//! the style it is based on, down to Normal, which sets everything.

use crate::model::{Color, Document};
use crate::text::{CharStyle, LineSpacing, ListStyle, ParagraphStyle, Story, TabStop, TextAlign, TextCase, TextPosition};
use crate::units::Length;
use serde::{Deserialize, Serialize};

/// The id of the style every other one is built on (never deleted).
pub const NORMAL: &str = "normal";

/// A named style.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextStyle {
    /// Never changes (renaming changes only `name`).
    pub id: String,
    pub name: String,
    /// The style it starts from (None only for Normal).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub based_on: Option<String>,
    /// What it sets itself.
    pub settings: Vec<Setting>,
}

/// One setting of a look.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Setting {
    Family(String),
    Weight(u16),
    Italic(bool),
    Size(Length),
    Color(Color),
    Tracking(i32),
    Axes(Vec<(String, f32)>),
    Case(TextCase),
    Underline(bool),
    Strike(bool),
    Position(TextPosition),
    UnderlineOffset(Option<i32>),
    UnderlineThickness(Option<i32>),
    StrikeOffset(Option<i32>),
    StrikeThickness(Option<i32>),
    Features(Vec<(String, u16)>),
    Align(TextAlign),
    Spacing(LineSpacing),
    SpaceBefore(Length),
    SpaceAfter(Length),
    IndentLeft(Length),
    IndentRight(Length),
    IndentFirst(Length),
    List(ListStyle),
    Tabs(Vec<TabStop>),
}

/// How many of the settings are about letters (they come first in `all`).
pub const CHAR_SETTINGS: usize = 16;

impl Setting {
    /// Put this setting into a look.
    pub fn apply(&self, c: &mut CharStyle, p: &mut ParagraphStyle) {
        match self {
            Setting::Family(v) => c.family = v.clone(),
            Setting::Weight(v) => c.weight = *v,
            Setting::Italic(v) => c.italic = *v,
            Setting::Size(v) => c.size = *v,
            Setting::Color(v) => c.color = *v,
            Setting::Tracking(v) => c.tracking = *v,
            Setting::Axes(v) => c.axes = v.clone(),
            Setting::Case(v) => c.case = *v,
            Setting::Underline(v) => c.underline = *v,
            Setting::Strike(v) => c.strike = *v,
            Setting::Position(v) => c.position = *v,
            Setting::UnderlineOffset(v) => c.underline_offset = *v,
            Setting::UnderlineThickness(v) => c.underline_thickness = *v,
            Setting::StrikeOffset(v) => c.strike_offset = *v,
            Setting::StrikeThickness(v) => c.strike_thickness = *v,
            Setting::Features(v) => c.features = v.clone(),
            Setting::Align(v) => p.align = *v,
            Setting::Spacing(v) => p.spacing = *v,
            Setting::SpaceBefore(v) => p.space_before = *v,
            Setting::SpaceAfter(v) => p.space_after = *v,
            Setting::IndentLeft(v) => p.indent_left = *v,
            Setting::IndentRight(v) => p.indent_right = *v,
            Setting::IndentFirst(v) => p.indent_first = *v,
            Setting::List(v) => p.list = *v,
            Setting::Tabs(v) => p.tabs = v.clone(),
        }
    }

    /// The same kind of setting (whatever its value)?
    pub fn same_kind(&self, other: &Setting) -> bool {
        std::mem::discriminant(self) == std::mem::discriminant(other)
    }

    pub fn is_char(&self) -> bool {
        !matches!(
            self,
            Setting::Align(_)
                | Setting::Spacing(_)
                | Setting::SpaceBefore(_)
                | Setting::SpaceAfter(_)
                | Setting::IndentLeft(_)
                | Setting::IndentRight(_)
                | Setting::IndentFirst(_)
                | Setting::List(_)
                | Setting::Tabs(_)
        )
    }
}

/// Every letter setting of a character style, always in the same order.
pub fn char_settings(c: &CharStyle) -> Vec<Setting> {
    vec![
        Setting::Family(c.family.clone()),
        Setting::Weight(c.weight),
        Setting::Italic(c.italic),
        Setting::Size(c.size),
        Setting::Color(c.color),
        Setting::Tracking(c.tracking),
        Setting::Axes(c.axes.clone()),
        Setting::Case(c.case),
        Setting::Underline(c.underline),
        Setting::Strike(c.strike),
        Setting::Position(c.position),
        Setting::UnderlineOffset(c.underline_offset),
        Setting::UnderlineThickness(c.underline_thickness),
        Setting::StrikeOffset(c.strike_offset),
        Setting::StrikeThickness(c.strike_thickness),
        Setting::Features(c.features.clone()),
    ]
}

/// Every paragraph setting, always in the same order.
pub fn paragraph_settings(p: &ParagraphStyle) -> Vec<Setting> {
    vec![
        Setting::Align(p.align),
        Setting::Spacing(p.spacing),
        Setting::SpaceBefore(p.space_before),
        Setting::SpaceAfter(p.space_after),
        Setting::IndentLeft(p.indent_left),
        Setting::IndentRight(p.indent_right),
        Setting::IndentFirst(p.indent_first),
        Setting::List(p.list),
        Setting::Tabs(p.tabs.clone()),
    ]
}

/// A whole look: letters and paragraph.
#[derive(Debug, Clone, PartialEq)]
pub struct Look {
    pub chars: CharStyle,
    pub para: ParagraphStyle,
}

impl Look {
    pub fn standard() -> Look {
        Look { chars: CharStyle::standard(), para: ParagraphStyle::standard() }
    }

    /// Every setting (letters first, then the paragraph).
    pub fn all(&self) -> Vec<Setting> {
        let mut v = char_settings(&self.chars);
        v.extend(paragraph_settings(&self.para));
        v
    }

    pub fn with(mut self, settings: &[Setting]) -> Look {
        for s in settings {
            s.apply(&mut self.chars, &mut self.para);
        }
        self
    }

    /// The settings where `self` differs from `base`.
    pub fn differences(&self, base: &Look) -> Vec<Setting> {
        self.all().into_iter().zip(base.all()).filter(|(a, b)| a != b).map(|(a, _)| a).collect()
    }
}

/// The styles a new document starts with: Normal, Title, Heading 1,
/// Heading 2, Body and Caption (owner, 12 Dec 2026).
pub fn ready_set() -> Vec<TextStyle> {
    let pt = Length::from_pt;
    let style = |id: &str, name: &str, settings: Vec<Setting>| TextStyle {
        id: id.into(),
        name: name.into(),
        based_on: Some(NORMAL.into()),
        settings,
    };
    vec![
        TextStyle { id: NORMAL.into(), name: "Normal".into(), based_on: None, settings: Look::standard().all() },
        style("title", "Title", vec![Setting::Size(pt(36.0)), Setting::Weight(700), Setting::Spacing(LineSpacing::Percent(1100)), Setting::SpaceAfter(pt(12.0))]),
        style("heading-1", "Heading 1", vec![Setting::Size(pt(24.0)), Setting::Weight(700), Setting::Spacing(LineSpacing::Percent(1150)), Setting::SpaceBefore(pt(12.0)), Setting::SpaceAfter(pt(6.0))]),
        style("heading-2", "Heading 2", vec![Setting::Size(pt(18.0)), Setting::Weight(600), Setting::SpaceBefore(pt(10.0)), Setting::SpaceAfter(pt(4.0))]),
        style("body", "Body", vec![Setting::Size(pt(11.0)), Setting::Spacing(LineSpacing::Percent(1400)), Setting::SpaceAfter(pt(6.0))]),
        style("caption", "Caption", vec![Setting::Size(pt(9.0)), Setting::Italic(true), Setting::Color(Color { r: 0x55, g: 0x55, b: 0x55 })]),
    ]
}

/// The style of the page numbers the app makes (Step 21c-3): Normal's font,
/// 9 pt. Added to a document with its first automatic page number.
pub fn page_number_style() -> TextStyle {
    TextStyle { id: "page-number".into(), name: "Page number".into(), based_on: Some(NORMAL.into()), settings: vec![Setting::Size(Length::from_pt(9.0))] }
}

/// The style a paragraph names (None = Normal).
pub fn style_id(p: &ParagraphStyle) -> &str {
    p.style.as_deref().unwrap_or(NORMAL)
}

pub fn find<'a>(styles: &'a [TextStyle], id: &str) -> Option<&'a TextStyle> {
    styles.iter().find(|s| s.id == id)
}

/// The styles from Normal up to `id` (Normal first). A style that cannot be
/// found counts as Normal; a loop (never made by the app) is cut.
fn chain<'a>(styles: &'a [TextStyle], id: &str) -> Vec<&'a TextStyle> {
    let mut out = Vec::new();
    let mut at = Some(id.to_string());
    while let Some(id) = at {
        let Some(s) = find(styles, &id) else { break };
        if out.iter().any(|x: &&TextStyle| x.id == s.id) || out.len() > 64 {
            break;
        }
        out.push(s);
        at = s.based_on.clone();
    }
    out.reverse();
    out
}

/// The whole look of a style.
pub fn look_in(styles: &[TextStyle], id: &str) -> Look {
    let mut look = Look::standard();
    for s in chain(styles, id) {
        look = look.with(&s.settings);
    }
    look
}

pub fn look(doc: &Document, id: &str) -> Look {
    look_in(&doc.text_styles, id)
}

/// Is `id` the style `of`, or built on it (through any number of styles)?
pub fn builds_on(styles: &[TextStyle], id: &str, of: &str) -> bool {
    chain(styles, id).iter().any(|s| s.id == of)
}

/// A paragraph's byte range in the story's text (without its "\n").
pub fn paragraph_bytes(story: &Story, index: usize) -> std::ops::Range<usize> {
    let mut start = 0;
    for (i, line) in story.text.split('\n').enumerate() {
        if i == index {
            return start..start + line.len();
        }
        start += line.len() + 1;
    }
    story.text.len()..story.text.len()
}

/// The style a run of text has: its own (words given a style) or its
/// paragraph's.
pub fn effective<'a>(c: &'a CharStyle, p: &'a ParagraphStyle) -> &'a str {
    c.style.as_deref().unwrap_or(style_id(p))
}

/// Do these letters have a style of their own (not their paragraph's)?
fn own_word_style(c: &CharStyle, p: &ParagraphStyle) -> bool {
    c.style.as_deref().is_some_and(|w| w != style_id(p))
}

/// The character styles of a paragraph's runs, with whether each has a
/// style of its own (an empty paragraph: the style at its place, the one
/// new typing there gets).
fn paragraph_runs(story: &Story, index: usize) -> Vec<CharStyle> {
    let range = paragraph_bytes(story, index);
    let mut out = Vec::new();
    let mut at = 0;
    for run in &story.runs {
        let end = at + run.len;
        if end > range.start && at < range.end {
            out.push(run.style.clone());
        }
        at = end;
    }
    if out.is_empty() {
        out.extend(story.style_at(range.start).cloned());
    }
    out
}

/// How text differs from its style.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Changes {
    /// A setting of the whole paragraph differs ("+"): its paragraph
    /// settings, or letters set the same way all through it.
    pub whole: bool,
    /// Only some words differ (a bold word): not a "+" for the paragraph.
    pub words: bool,
}

/// The paragraph's own look: its paragraph settings and, per letter
/// setting, the value its text shares (words with a style of their own
/// left out; words set differently do not count: the style's value).
pub fn paragraph_look(story: &Story, index: usize, style: &Look, styles: &[TextStyle]) -> (Look, Changes) {
    let mut changes = Changes::default();
    let Some(p) = story.paragraphs.get(index) else { return (style.clone(), changes) };
    let mut para = p.clone();
    para.style = style.para.style.clone();
    para.list_start = None;
    let mut own = Look { chars: style.chars.clone(), para };
    let all = paragraph_runs(story, index);
    // Words with their own style: compared with that style.
    for c in all.iter().filter(|c| own_word_style(c, p)) {
        if char_settings(c) != char_settings(&look_in(styles, effective(c, p)).chars) {
            changes.words = true;
        }
    }
    let runs: Vec<Vec<Setting>> = all.iter().filter(|c| !own_word_style(c, p)).map(char_settings).collect();
    let base = char_settings(&style.chars);
    for (k, b) in base.iter().enumerate() {
        let Some(first) = runs.first().map(|r| &r[k]) else { break };
        if runs.iter().all(|r| &r[k] == first) {
            if first != b {
                changes.whole = true;
                first.apply(&mut own.chars, &mut ParagraphStyle::standard());
            }
        } else {
            changes.words = true;
        }
    }
    if paragraph_settings(&own.para) != paragraph_settings(&style.para) {
        changes.whole = true;
    }
    (own, changes)
}

/// How a paragraph differs from the style it names.
pub fn paragraph_changes(styles: &[TextStyle], story: &Story, index: usize) -> Changes {
    let Some(p) = story.paragraphs.get(index) else { return Changes::default() };
    paragraph_look(story, index, &look_in(styles, style_id(p)), styles).1
}

/// Does the range cover every letter of each paragraph it touches (or
/// nothing: a cursor)? Then a style goes to the paragraphs, else to the words.
pub fn covers_paragraphs(story: &Story, range: &std::ops::Range<usize>) -> bool {
    if range.is_empty() {
        return true;
    }
    story.paragraphs_in(range.clone()).all(|i| {
        let p = paragraph_bytes(story, i);
        p.is_empty() || (range.start <= p.start && range.end >= p.end)
    })
}

/// The selected letters (each with its paragraph) of a range.
fn selected_runs(story: &Story, range: &std::ops::Range<usize>) -> Vec<(CharStyle, ParagraphStyle)> {
    let mut out = Vec::new();
    let mut at = 0;
    for run in &story.runs {
        let end = at + run.len;
        if end > range.start && at < range.end {
            let p = story.paragraphs.get(story.paragraph_index(at.max(range.start))).cloned().unwrap_or_else(ParagraphStyle::standard);
            out.push((run.style.clone(), p));
        }
        at = end;
    }
    out
}

/// The style names of selected words (their own, or their paragraph's).
pub fn selection_styles(story: &Story, range: &std::ops::Range<usize>) -> Vec<String> {
    selected_runs(story, range).iter().map(|(c, p)| effective(c, p).to_string()).collect()
}

/// Do the selected words differ from their style ("+" for a selection)?
pub fn selection_changed(styles: &[TextStyle], story: &Story, range: &std::ops::Range<usize>) -> bool {
    selected_runs(story, range).iter().any(|(c, p)| char_settings(c) != char_settings(&look_in(styles, effective(c, p)).chars))
}

/// The look of the first selected letters: their letters, the paragraph
/// settings of their paragraph (or of their own style when the words have
/// one), and that style's id.
pub fn selection_look(styles: &[TextStyle], story: &Story, range: &std::ops::Range<usize>) -> Option<(String, Look)> {
    let (c, p) = selected_runs(story, range).into_iter().next()?;
    Some(letters_look(styles, &c, &p))
}

/// The look of letters in a paragraph: their letters, the paragraph's
/// settings (or their own style's when they have one), and that style's id.
pub fn letters_look(styles: &[TextStyle], c: &CharStyle, p: &ParagraphStyle) -> (String, Look) {
    let id = effective(c, p).to_string();
    let mut chars = c.clone();
    chars.style = None;
    let para = if own_word_style(c, p) {
        look_in(styles, &id).para
    } else {
        let mut para = p.clone();
        para.style = None;
        para.list_start = None;
        para
    };
    (id, Look { chars, para })
}

/// The letters a style gives text typed in paragraph `p` (named after the
/// style unless it is the paragraph's own).
pub fn typing_letters(styles: &[TextStyle], id: &str, p: &ParagraphStyle) -> CharStyle {
    let mut c = look_in(styles, id).chars;
    c.style = (id != style_id(p)).then(|| id.to_string());
    c
}

/// Do letters differ from their style?
pub fn letters_changed(styles: &[TextStyle], c: &CharStyle, p: &ParagraphStyle) -> bool {
    char_settings(c) != char_settings(&look_in(styles, effective(c, p)).chars)
}

/// Each run of the paragraph changed by `change` (a run that only partly
/// lies in the paragraph is cut first).
fn restyle_paragraph(story: &Story, index: usize, change: &dyn Fn(&mut CharStyle)) -> Story {
    let range = paragraph_bytes(story, index);
    if range.is_empty() {
        // An empty paragraph: its typing style is the run at its place.
        let mut s = story.clone();
        if s.text.is_empty() {
            if let Some(r) = s.runs.first_mut() {
                change(&mut r.style);
            }
        }
        return s;
    }
    story.restyle(range, change)
}

/// Letter settings `from` put onto `c` where `which` says so.
fn put_letters(c: &mut CharStyle, from: &[Setting], which: &[bool]) {
    let mut ignore = ParagraphStyle::standard();
    for (k, t) in from.iter().enumerate() {
        if which[k] {
            t.apply(c, &mut ignore);
        }
    }
}

/// Give paragraph `index` the style `new` (its look replaced): its
/// paragraph settings and the letters set all through it take the new
/// style's look; words set on their own (a bold word, words with a style of
/// their own) stay, unless `clear`. A hand-made list stays when neither
/// style has a list.
pub fn apply_to_paragraph(styles: &[TextStyle], story: &Story, index: usize, new: &str, clear: bool) -> Story {
    let Some(p) = story.paragraphs.get(index).cloned() else { return story.clone() };
    let old_look = look_in(styles, style_id(&p));
    let new_look = look_in(styles, new);
    let runs: Vec<Vec<Setting>> = paragraph_runs(story, index).iter().filter(|c| !own_word_style(c, &p)).map(char_settings).collect();
    let target = char_settings(&new_look.chars);
    let old = char_settings(&old_look.chars);
    // Per letter setting: is it to be replaced in every run?
    let replace: Vec<bool> = (0..target.len())
        .map(|k| clear || runs.iter().all(|r| r[k] == old[k]) || runs.iter().all(|r| r[k] == runs[0][k]))
        .collect();
    let all = vec![true; target.len()];
    let mut s = restyle_paragraph(story, index, &|c: &mut CharStyle| {
        if c.style.as_deref() == Some(new) || (clear && c.style.is_some()) {
            // Words with this style (or all words, clearing) are the paragraph's now.
            c.style = None;
            if clear {
                put_letters(c, &target, &all);
            }
            return;
        }
        if own_word_style(c, &p) {
            return;
        }
        c.style = None;
        put_letters(c, &target, &replace);
    });
    let mut para = new_look.para.clone();
    para.style = (new != NORMAL).then(|| new.to_string());
    para.list_start = p.list_start;
    if !clear && new_look.para.list == ListStyle::None && old_look.para.list == ListStyle::None {
        para.list = p.list;
    }
    if para.list == ListStyle::None {
        para.list_start = None;
    }
    s.paragraphs[index] = para;
    s
}

/// Give the words in `range` the style `new`: its letter settings exactly
/// (the paragraphs keep their own settings); words whose paragraph has that
/// style simply become the paragraph's again.
pub fn apply_to_words(styles: &[TextStyle], story: &Story, range: std::ops::Range<usize>, new: &str) -> Story {
    let letters = char_settings(&look_in(styles, new).chars);
    let all = vec![true; letters.len()];
    let mut s = story.clone();
    for i in story.paragraphs_in(range.clone()) {
        let p = paragraph_bytes(story, i);
        let part = range.start.max(p.start)..range.end.min(p.end);
        if part.is_empty() {
            continue;
        }
        let mine = (style_id(&story.paragraphs[i]) != new).then(|| new.to_string());
        s = s.restyle(part, &|c: &mut CharStyle| {
            put_letters(c, &letters, &all);
            c.style = mine.clone();
        });
    }
    s
}

/// The styles changed from `old` to `new`: every setting of the text still
/// equal to its style's old look takes the new value; own changes stay.
pub fn follow_story(story: &Story, old: &[TextStyle], new: &[TextStyle]) -> Story {
    let mut looks: std::collections::BTreeMap<String, (Look, Look)> = std::collections::BTreeMap::new();
    let mut ids: Vec<String> = old.iter().chain(new.iter()).map(|s| s.id.clone()).collect();
    ids.push(NORMAL.into());
    for id in ids {
        let (a, b) = (look_in(old, &id), look_in(new, &id));
        if a != b {
            looks.insert(id, (a, b));
        }
    }
    if looks.is_empty() {
        return story.clone();
    }
    let mut s = story.clone();
    for i in 0..s.paragraphs.len() {
        let pid = style_id(&s.paragraphs[i]).to_string();
        let touched = paragraph_runs(&s, i).iter().any(|c| looks.contains_key(c.style.as_deref().unwrap_or(&pid)));
        if touched {
            s = restyle_paragraph(&s, i, &|c: &mut CharStyle| {
                let Some((o, n)) = looks.get(c.style.as_deref().unwrap_or(&pid)) else { return };
                let (now, olds, news) = (char_settings(c), char_settings(&o.chars), char_settings(&n.chars));
                let which: Vec<bool> = (0..now.len()).map(|k| now[k] == olds[k]).collect();
                put_letters(c, &news, &which);
            });
        }
        if let Some((o, n)) = looks.get(&pid) {
            let p = &mut s.paragraphs[i];
            let now = paragraph_settings(p);
            let (olds, news) = (paragraph_settings(&o.para), paragraph_settings(&n.para));
            let mut ignore = CharStyle::standard();
            for k in 0..now.len() {
                if now[k] == olds[k] {
                    news[k].apply(&mut ignore, p);
                }
            }
        }
    }
    s
}

/// Pasted words whose paragraph does not come along (the first paragraph
/// of a piece joins the paragraph it lands in) keep their style's name.
pub fn keep_names_when_joining(piece: &mut Story, into: &ParagraphStyle) {
    let Some(first) = piece.paragraphs.first().cloned() else { return };
    if style_id(&first) == style_id(into) {
        return;
    }
    let end = paragraph_bytes(piece, 0).end;
    let id = style_id(&first).to_string();
    let range = 0..end;
    if range.is_empty() {
        return;
    }
    *piece = piece.restyle(range, &|c: &mut CharStyle| {
        if c.style.is_none() {
            c.style = Some(id.clone());
        }
    });
    // Words now named after the paragraph they land in are simply its own.
    let target = style_id(into).to_string();
    *piece = piece.restyle(0..end, &|c: &mut CharStyle| {
        if c.style.as_deref() == Some(target.as_str()) {
            c.style = None;
        }
    });
}

/// A free id for a new style ("s1", "s2" ...).
pub fn new_id(styles: &[TextStyle]) -> String {
    (1..).map(|n| format!("s{n}")).find(|id| find(styles, id).is_none()).unwrap_or_default()
}

/// The styles the stories name, with every style they are built on
/// (for the clipboard: pasted text brings its styles).
pub fn used_by<'a>(styles: &[TextStyle], stories: impl IntoIterator<Item = &'a Story>) -> Vec<TextStyle> {
    let mut ids: Vec<String> = Vec::new();
    for story in stories {
        let named = story.paragraphs.iter().map(style_id).chain(story.runs.iter().filter_map(|r| r.style.style.as_deref()));
        for name in named {
            for s in chain(styles, name) {
                if !ids.contains(&s.id) {
                    ids.push(s.id.clone());
                }
            }
        }
    }
    styles.iter().filter(|s| ids.contains(&s.id)).cloned().collect()
}

/// Bring styles from elsewhere (another document's copy) into `target`: a
/// style with the same name stays the target's own (the pasted text keeps
/// its look, "+" where they differ); others are added, keeping their look.
/// The new list and how each incoming id is called now.
pub fn merge(target: &[TextStyle], incoming: &[TextStyle]) -> (Vec<TextStyle>, std::collections::BTreeMap<String, String>) {
    let mut out = target.to_vec();
    let mut map = std::collections::BTreeMap::new();
    fn bring(id: &str, incoming: &[TextStyle], out: &mut Vec<TextStyle>, map: &mut std::collections::BTreeMap<String, String>, depth: usize) -> String {
        if let Some(m) = map.get(id) {
            return m.clone();
        }
        let Some(s) = find(incoming, id) else { return NORMAL.to_string() };
        let here = out.iter().find(|t| t.name.eq_ignore_ascii_case(&s.name)).map(|t| t.id.clone());
        let mapped = match here {
            Some(h) => h,
            None if depth > 64 => NORMAL.to_string(),
            None => {
                let parent = s.based_on.as_ref().map(|p| bring(p, incoming, out, map, depth + 1));
                let look = look_in(incoming, &s.id);
                let settings = match &parent {
                    Some(p) => look.differences(&look_in(out, p)),
                    None => look.all(),
                };
                let new = if find(out, &s.id).is_none() { s.id.clone() } else { new_id(out) };
                out.push(TextStyle { id: new.clone(), name: s.name.clone(), based_on: parent.or_else(|| Some(NORMAL.to_string())), settings });
                new
            }
        };
        map.insert(id.to_string(), mapped.clone());
        mapped
    }
    for s in incoming {
        bring(&s.id, incoming, &mut out, &mut map, 0);
    }
    (out, map)
}

/// The story's paragraphs named as `map` says.
pub fn rename_in(story: &mut Story, map: &std::collections::BTreeMap<String, String>) {
    for p in &mut story.paragraphs {
        if let Some(to) = map.get(style_id(p)) {
            p.style = (to != NORMAL).then(|| to.clone());
        }
    }
    for r in &mut story.runs {
        if let Some(to) = r.style.style.as_ref().and_then(|w| map.get(w)) {
            r.style.style = Some(to.clone());
        }
    }
}

/// Text on the clipboard: the story and the styles it uses.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoryClip {
    #[serde(flatten)]
    pub story: Story,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub text_styles: Vec<TextStyle>,
}

impl StoryClip {
    pub fn of(doc: &Document, story: Story) -> StoryClip {
        let text_styles = used_by(&doc.text_styles, [&story]);
        StoryClip { story, text_styles }
    }

    /// The story with its styles brought into `doc` (the new styles list
    /// when it changes).
    pub fn into_doc(self, doc: &Document) -> (Story, Option<Vec<TextStyle>>) {
        let mut story = self.story;
        let (styles, map) = merge(&doc.text_styles, &self.text_styles);
        rename_in(&mut story, &map);
        let changed = (styles != doc.text_styles).then_some(styles);
        (story, changed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::Run;

    fn story(text: &str) -> Story {
        Story::plain(text, CharStyle::standard(), ParagraphStyle::standard())
    }

    #[test]
    fn pasted_styles_join_by_name_or_are_added() {
        let mut theirs = ready_set();
        theirs.push(TextStyle { id: "s1".into(), name: "Quote".into(), based_on: Some("body".into()), settings: vec![Setting::Italic(true)] });
        let mut ours = ready_set();
        ours.push(TextStyle { id: "s1".into(), name: "Other".into(), based_on: None, settings: Vec::new() });
        // Our Body is bigger: the added Quote keeps its own look anyway.
        ours.iter_mut().find(|s| s.id == "body").unwrap().settings = vec![Setting::Size(Length::from_pt(20.0))];
        let (out, map) = merge(&ours, &used_by(&theirs, [&Story { paragraphs: vec![ParagraphStyle { style: Some("s1".into()), ..ParagraphStyle::standard() }], ..story("q") }]));
        assert_eq!(map["body"], "body");
        let quote = &map["s1"];
        assert_ne!(quote, "s1");
        assert_eq!(look_in(&out, quote), look_in(&theirs, "s1"));
        assert_eq!(find(&out, quote).unwrap().based_on.as_deref(), Some("body"));
    }

    #[test]
    fn a_style_given_to_words_stays_theirs_and_follows_its_style() {
        let styles = ready_set();
        let s = story("plain and quoted words");
        assert!(!covers_paragraphs(&s, &(10..16)));
        assert!(covers_paragraphs(&s, &(0..22)));
        let s = apply_to_words(&styles, &s, 10..16, "caption");
        assert_eq!(s.style_at(11).unwrap().style.as_deref(), Some("caption"));
        assert!(s.style_at(11).unwrap().italic);
        assert_eq!(s.paragraphs[0].style, None);
        assert_eq!(selection_styles(&s, &(10..16)), vec!["caption".to_string()]);
        assert!(!selection_changed(&styles, &s, &(10..16)));
        // The paragraph becomes Body: the caption words stay captions.
        let s = apply_to_paragraph(&styles, &s, 0, "body", false);
        assert!(s.style_at(11).unwrap().italic);
        assert_eq!(s.style_at(0).unwrap().size, Length::from_pt(11.0));
        // Caption gets red: only its words follow.
        let mut changed = styles.clone();
        changed.iter_mut().find(|t| t.id == "caption").unwrap().settings.push(Setting::Color(Color { r: 255, g: 0, b: 0 }));
        let s = follow_story(&s, &styles, &changed);
        assert_eq!(s.style_at(11).unwrap().color.r, 255);
        assert_eq!(s.style_at(0).unwrap().color.r, 0);
        // Pasted into a Normal paragraph, a Body line keeps its name.
        let mut piece = s.slice(0..5);
        keep_names_when_joining(&mut piece, &ParagraphStyle::standard());
        assert_eq!(piece.runs[0].style.style.as_deref(), Some("body"));
    }

    #[test]
    fn styles_build_on_each_other() {
        let mut styles = ready_set();
        let h = look_in(&styles, "heading-1");
        assert_eq!(h.chars.size, Length::from_pt(24.0));
        assert_eq!(h.chars.family, CharStyle::standard().family);
        // Normal changes: the heading follows where it sets nothing itself.
        styles[0].settings.push(Setting::Color(Color { r: 200, g: 0, b: 0 }));
        assert_eq!(look_in(&styles, "heading-1").chars.color.r, 200);
        assert!(builds_on(&styles, "heading-1", NORMAL));
        assert!(!builds_on(&styles, NORMAL, "heading-1"));
    }

    #[test]
    fn applying_a_style_keeps_bold_words_and_clear_takes_them_away() {
        let styles = ready_set();
        let bold = CharStyle { weight: 700, ..CharStyle::standard() };
        let mut s = Story::from_pieces(&[("a ", CharStyle::standard()), ("big", bold), (" word\nnext", CharStyle::standard())], ParagraphStyle::standard());
        assert_eq!(paragraph_changes(&styles, &s, 0), Changes { whole: false, words: true });
        s = apply_to_paragraph(&styles, &s, 0, "body", false);
        assert_eq!(s.paragraphs[0].style.as_deref(), Some("body"));
        assert_eq!(s.style_at(2).unwrap().weight, 700);
        assert_eq!(s.style_at(0).unwrap().size, Length::from_pt(11.0));
        assert_eq!(s.style_at(2).unwrap().size, Length::from_pt(11.0));
        // The next paragraph is untouched.
        assert_eq!(s.style_at(s.text.len() - 1).unwrap().size, Length::from_pt(12.0));
        assert!(!paragraph_changes(&styles, &s, 0).whole);
        s = apply_to_paragraph(&styles, &s, 0, "body", true);
        assert_eq!(s.style_at(2).unwrap().weight, 400);
        assert_eq!(paragraph_changes(&styles, &s, 0), Changes::default());
    }

    #[test]
    fn a_whole_paragraph_change_is_a_plus_and_follows_no_more() {
        let styles = ready_set();
        let mut s = apply_to_paragraph(&styles, &story("Hello"), 0, "body", false);
        s.runs = vec![Run { len: 5, style: CharStyle { size: Length::from_pt(30.0), ..s.runs[0].style.clone() } }];
        assert!(paragraph_changes(&styles, &s, 0).whole);
        // The style changes its color and size: the color follows, the
        // paragraph's own size stays.
        let mut changed = styles.clone();
        changed.iter_mut().find(|t| t.id == "body").unwrap().settings.extend([Setting::Color(Color { r: 9, g: 9, b: 9 }), Setting::Size(Length::from_pt(14.0))]);
        let s = follow_story(&s, &styles, &changed);
        assert_eq!(s.runs[0].style.color.r, 9);
        assert_eq!(s.runs[0].style.size, Length::from_pt(30.0));
    }
}
