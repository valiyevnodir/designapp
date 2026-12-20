//! Cutting a JPEG WITHOUT LOSS (owner, 18 Dec 2026): the picture is never
//! turned into pixels and packed again; only its packing is undone, the
//! blocks outside the part kept are dropped, and the rest is packed again
//! with the very same numbers (the way `jpegtran -crop` does it).
//!
//! A JPEG is made of squares of 8 x 8 pixels (8, 16 or 16 x 8 for colour
//! pictures whose colour is kept at half size: the "grid"). The LEFT and TOP
//! edge of a cut must lie on that grid, so they move left/up to the nearest
//! grid line (up to 15 pixels more are kept); the RIGHT and BOTTOM edges can
//! be anywhere (the size written in the file is simply smaller).
//!
//! Read: baseline, extended and progressive JPEGs with Huffman packing, 8
//! bits, 1 to 4 colour channels (gray, colour, CMYK), restart markers. Not
//! read (None: the caller keeps the whole JPEG): arithmetic packing,
//! lossless and hierarchical JPEGs, 12-bit ones. Written: one sequential
//! scan with Huffman tables made for this picture (usually smaller than the
//! original's); every other marker (EXIF, colour profile, Adobe, comments)
//! and the quantization tables are kept as they were.

/// A part of a picture in pixels: left, top, right, bottom.
pub type Part = (u32, u32, u32, u32);

/// Zigzag position -> place in the 8 x 8 block.
const ZIGZAG: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37,
    44, 51, 58, 59, 52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

/// The grid a JPEG can be cut on without loss (pixels across, down, in the
/// stored picture before its EXIF orientation), or None when it cannot be
/// read.
pub fn grid(bytes: &[u8]) -> Option<(u32, u32)> {
    let frame = parse(bytes)?.frame;
    Some(frame.grid())
}

/// Cuts the stored (not turned) picture to `part` = (left, top, right,
/// bottom) pixels. The left and top move to the grid unless `exact` (then a
/// part off the grid gives None). Returns the new JPEG and the part it
/// really holds.
pub fn cut(bytes: &[u8], part: Part, exact: bool) -> Option<(Vec<u8>, Part)> {
    let parsed = parse(bytes)?;
    let frame = &parsed.frame;
    let (gw, gh) = frame.grid();
    let (l, t, r, b) = part;
    if r > frame.width || b > frame.height || r <= l || b <= t {
        return None;
    }
    let (l0, t0) = (l / gw * gw, t / gh * gh);
    if exact && (l0, t0) != (l, t) {
        return None;
    }
    let kept = (l0, t0, r, b);
    // The blocks kept, per component (in that component's own blocks).
    let (mcu_l, mcu_t) = (l0 / gw, t0 / gh);
    let regions: Vec<Region> = frame
        .comps
        .iter()
        .map(|c| {
            if parsed.progressive {
                // Refinement scans need every block's earlier numbers.
                return Region { x: 0, y: 0, w: frame.blocks_w(c), h: frame.blocks_h(c) };
            }
            let (h, v) = if frame.comps.len() == 1 { (1, 1) } else { (c.h as u32, c.v as u32) };
            let x = mcu_l * h;
            let y = mcu_t * v;
            let new_w = frame.comp_blocks(r - l0, c, true);
            let new_h = frame.comp_blocks(b - t0, c, false);
            Region { x, y, w: new_w, h: new_h }
        })
        .collect();
    let coefs = decode(bytes, &parsed, &regions)?;
    // The new picture: the kept blocks of each component.
    let new = Frame { width: r - l0, height: b - t0, ..frame.clone() };
    let mut planes = Vec::with_capacity(new.comps.len());
    for (i, c) in new.comps.iter().enumerate() {
        let (w, h) = (new.blocks_w(c), new.blocks_h(c));
        let reg = &regions[i];
        let (ox, oy) = if parsed.progressive {
            let (hh, vv) = if new.comps.len() == 1 { (1, 1) } else { (c.h as u32, c.v as u32) };
            (mcu_l * hh, mcu_t * vv)
        } else {
            (0, 0)
        };
        let mut plane = vec![[0i16; 64]; (w * h) as usize];
        for y in 0..h {
            for x in 0..w {
                let (sx, sy) = (ox + x, oy + y);
                if sx < reg.w && sy < reg.h {
                    plane[(y * w + x) as usize] = coefs[i][(sy * reg.w + sx) as usize];
                }
            }
        }
        planes.push(plane);
    }
    let out = encode(bytes, &parsed, &new, &planes)?;
    Some((out, kept))
}

#[derive(Clone, Debug)]
struct Comp {
    id: u8,
    h: u8,
    v: u8,
    tq: u8,
}

#[derive(Clone, Debug)]
struct Frame {
    width: u32,
    height: u32,
    comps: Vec<Comp>,
    hmax: u8,
    vmax: u8,
}

impl Frame {
    fn grid(&self) -> (u32, u32) {
        if self.comps.len() == 1 { (8, 8) } else { (8 * self.hmax as u32, 8 * self.vmax as u32) }
    }
    fn mcus(&self) -> (u32, u32) {
        let (gw, gh) = self.grid();
        (self.width.div_ceil(gw), self.height.div_ceil(gh))
    }
    /// Blocks stored across / down for a component (whole MCUs).
    fn blocks_w(&self, c: &Comp) -> u32 {
        if self.comps.len() == 1 { self.width.div_ceil(8) } else { self.mcus().0 * c.h as u32 }
    }
    fn blocks_h(&self, c: &Comp) -> u32 {
        if self.comps.len() == 1 { self.height.div_ceil(8) } else { self.mcus().1 * c.v as u32 }
    }
    /// Blocks of a component covering `pixels` across (or down), in whole MCUs.
    fn comp_blocks(&self, pixels: u32, c: &Comp, across: bool) -> u32 {
        if self.comps.len() == 1 {
            return pixels.div_ceil(8);
        }
        let (gw, gh) = self.grid();
        if across { pixels.div_ceil(gw) * c.h as u32 } else { pixels.div_ceil(gh) * c.v as u32 }
    }
    /// Blocks a single-component (non-interleaved) scan goes through.
    fn scan_blocks(&self, c: &Comp) -> (u32, u32) {
        let cw = (self.width * c.h as u32).div_ceil(self.hmax as u32);
        let ch = (self.height * c.v as u32).div_ceil(self.vmax as u32);
        (cw.div_ceil(8), ch.div_ceil(8))
    }
}

struct Region {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}

#[derive(Clone, Default)]
struct Huff {
    /// Codes by length: (code, length) -> value, through `maxcode`/`valptr`.
    lookup: Vec<(u16, u8, u8)>,
    maxcode: [i32; 18],
    valptr: [i32; 17],
    mincode: [i32; 17],
    values: Vec<u8>,
    /// Fast table: the next 9 bits -> (length, value); length 0 = slow path.
    fast: Vec<(u8, u8)>,
}

impl Huff {
    fn new(counts: &[u8; 16], values: &[u8]) -> Option<Huff> {
        let mut h = Huff { values: values.to_vec(), fast: vec![(0, 0); 512], ..Default::default() };
        let mut code: i32 = 0;
        let mut k: i32 = 0;
        for len in 1..=16usize {
            let n = counts[len - 1] as i32;
            if n == 0 {
                h.maxcode[len] = -1;
            } else {
                h.valptr[len] = k;
                h.mincode[len] = code;
                for _ in 0..n {
                    let value = *values.get(k as usize)?;
                    if len <= 9 {
                        let shift = 9 - len;
                        let base = (code as usize) << shift;
                        for extra in 0..(1usize << shift) {
                            h.fast[base + extra] = (len as u8, value);
                        }
                    }
                    h.lookup.push((code as u16, len as u8, value));
                    code += 1;
                    k += 1;
                }
                h.maxcode[len] = code - 1;
                if code > (1 << len) {
                    return None;
                }
            }
            code <<= 1;
        }
        h.maxcode[17] = i32::MAX;
        Some(h)
    }
}

struct Scan {
    comps: Vec<(usize, u8, u8)>, // component index, DC table, AC table
    ss: u8,
    se: u8,
    ah: u8,
    al: u8,
    /// Where its packed data starts (after the SOS header).
    data: usize,
    /// The tables and restart interval in force for it.
    dc: [Option<Huff>; 4],
    ac: [Option<Huff>; 4],
    restart: u32,
}

struct Parsed {
    frame: Frame,
    progressive: bool,
    scans: Vec<Scan>,
    /// Marker segments copied to the new file (APPn, COM, DQT): (start, end).
    keep: Vec<(usize, usize)>,
    /// Any quantization table with 16-bit values (then SOF1 is written).
    wide_tables: bool,
}

fn parse(bytes: &[u8]) -> Option<Parsed> {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return None;
    }
    let mut frame: Option<Frame> = None;
    let mut progressive = false;
    let mut dc: [Option<Huff>; 4] = Default::default();
    let mut ac: [Option<Huff>; 4] = Default::default();
    let mut restart = 0u32;
    let mut scans = Vec::new();
    let mut keep = Vec::new();
    let mut wide_tables = false;
    let mut i = 2;
    loop {
        // Find the next marker.
        while i < bytes.len() && bytes[i] != 0xFF {
            i += 1;
        }
        while i < bytes.len() && bytes[i] == 0xFF {
            i += 1;
        }
        let marker = *bytes.get(i)?;
        i += 1;
        if marker == 0xD9 {
            break;
        }
        if (0xD0..=0xD7).contains(&marker) || marker == 0x01 {
            continue;
        }
        let len = u16::from_be_bytes([*bytes.get(i)?, *bytes.get(i + 1)?]) as usize;
        let seg = bytes.get(i + 2..i + len)?;
        let start = i - 2;
        let end = i + len;
        match marker {
            0xC0..=0xC2 => {
                progressive = marker == 0xC2;
                if seg[0] != 8 {
                    return None;
                }
                let height = u16::from_be_bytes([seg[1], seg[2]]) as u32;
                let width = u16::from_be_bytes([seg[3], seg[4]]) as u32;
                let n = seg[5] as usize;
                if height == 0 || width == 0 || !(1..=4).contains(&n) {
                    return None;
                }
                let mut comps = Vec::new();
                for k in 0..n {
                    let c = seg.get(6 + k * 3..9 + k * 3)?;
                    let (h, v) = (c[1] >> 4, c[1] & 15);
                    if !(1..=4).contains(&h) || !(1..=4).contains(&v) {
                        return None;
                    }
                    comps.push(Comp { id: c[0], h, v, tq: c[2] });
                }
                let hmax = comps.iter().map(|c| c.h).max()?;
                let vmax = comps.iter().map(|c| c.v).max()?;
                frame = Some(Frame { width, height, comps, hmax, vmax });
            }
            0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF => return None, // lossless, hierarchical, arithmetic
            0xC4 => {
                let mut p = 0;
                while p < seg.len() {
                    let tc = seg[p] >> 4;
                    let th = (seg[p] & 15) as usize;
                    let counts: [u8; 16] = seg.get(p + 1..p + 17)?.try_into().ok()?;
                    let total: usize = counts.iter().map(|&c| c as usize).sum();
                    let values = seg.get(p + 17..p + 17 + total)?;
                    let table = Huff::new(&counts, values)?;
                    if th > 3 {
                        return None;
                    }
                    if tc == 0 { dc[th] = Some(table) } else { ac[th] = Some(table) }
                    p += 17 + total;
                }
            }
            0xDB => {
                let mut p = 0;
                while p < seg.len() {
                    let wide = seg[p] >> 4 == 1;
                    wide_tables |= wide;
                    p += 1 + if wide { 128 } else { 64 };
                }
                keep.push((start, end));
            }
            0xDD => restart = u16::from_be_bytes([seg[0], seg[1]]) as u32,
            0xDA => {
                let f = frame.as_ref()?;
                let n = seg[0] as usize;
                let mut comps = Vec::new();
                for k in 0..n {
                    let id = seg[1 + k * 2];
                    let tables = seg[2 + k * 2];
                    let index = f.comps.iter().position(|c| c.id == id)?;
                    comps.push((index, tables >> 4, tables & 15));
                }
                let p = 1 + n * 2;
                let (ss, se, a) = (seg[p], seg[p + 1], seg[p + 2]);
                if se > 63 || ss > se || (comps.len() > 1 && ss != 0) {
                    return None;
                }
                scans.push(Scan { comps, ss, se, ah: a >> 4, al: a & 15, data: end, dc: dc.clone(), ac: ac.clone(), restart });
                // Skip the packed data to the next real marker.
                i = end;
                while i + 1 < bytes.len() {
                    if bytes[i] == 0xFF && bytes[i + 1] != 0 && !(0xD0..=0xD7).contains(&bytes[i + 1]) {
                        break;
                    }
                    i += 1;
                }
                continue;
            }
            0xE0..=0xEF | 0xFE => keep.push((start, end)),
            _ => {}
        }
        i = end;
    }
    let frame = frame?;
    if scans.is_empty() {
        return None;
    }
    Some(Parsed { frame, progressive, scans, keep, wide_tables })
}

/// Reads bits from packed data (0xFF 0x00 = 0xFF; stops at a marker).
struct Bits<'a> {
    data: &'a [u8],
    pos: usize,
    acc: u64,
    count: u32,
    /// A marker was reached: zeros are fed from now on.
    ended: bool,
}

impl<'a> Bits<'a> {
    fn new(data: &'a [u8], pos: usize) -> Bits<'a> {
        Bits { data, pos, acc: 0, count: 0, ended: false }
    }
    fn fill(&mut self) {
        while self.count <= 56 {
            let mut byte = 0u8;
            if !self.ended {
                match self.data.get(self.pos) {
                    Some(&0xFF) => match self.data.get(self.pos + 1) {
                        Some(&0x00) => {
                            byte = 0xFF;
                            self.pos += 2;
                        }
                        _ => self.ended = true,
                    },
                    Some(&b) => {
                        byte = b;
                        self.pos += 1;
                    }
                    None => self.ended = true,
                }
            }
            self.acc |= (byte as u64) << (56 - self.count);
            self.count += 8;
        }
    }
    fn peek(&mut self, n: u32) -> u32 {
        if self.count < n {
            self.fill();
        }
        (self.acc >> (64 - n)) as u32
    }
    fn skip(&mut self, n: u32) {
        self.acc <<= n;
        self.count -= n;
    }
    fn bits(&mut self, n: u32) -> u32 {
        if n == 0 {
            return 0;
        }
        let v = self.peek(n);
        self.skip(n);
        v
    }
    fn bit(&mut self) -> bool {
        self.bits(1) == 1
    }
    fn decode(&mut self, h: &Huff) -> Option<u8> {
        let (len, value) = h.fast[self.peek(9) as usize];
        if len > 0 {
            self.skip(len as u32);
            return Some(value);
        }
        let code = self.peek(16) as i32;
        for len in 10..=16 {
            let c = code >> (16 - len);
            if h.maxcode[len] >= 0 && c <= h.maxcode[len] {
                self.skip(len as u32);
                let k = h.valptr[len] + c - h.mincode[len];
                return h.values.get(k as usize).copied();
            }
        }
        None
    }
    /// The value of `s` bits read as a JPEG difference (Annex F "EXTEND").
    fn extend(&mut self, s: u8) -> i32 {
        if s == 0 {
            return 0;
        }
        let v = self.bits(s as u32) as i32;
        if v < 1 << (s - 1) { v - (1 << s) + 1 } else { v }
    }
    /// After a restart interval: the next RSTn marker.
    fn restart(&mut self) {
        self.acc = 0;
        self.count = 0;
        self.ended = false;
        while self.pos + 1 < self.data.len() {
            if self.data[self.pos] == 0xFF && (0xD0..=0xD7).contains(&self.data[self.pos + 1]) {
                self.pos += 2;
                return;
            }
            self.pos += 1;
        }
    }
}

/// All scans decoded: the numbers of every kept block (per component, in
/// its region, zigzag order undone: natural order).
fn decode(bytes: &[u8], p: &Parsed, regions: &[Region]) -> Option<Vec<Vec<[i16; 64]>>> {
    let f = &p.frame;
    let mut coefs: Vec<Vec<[i16; 64]>> = regions.iter().map(|r| vec![[0i16; 64]; (r.w * r.h) as usize]).collect();
    for scan in &p.scans {
        let mut bits = Bits::new(bytes, scan.data);
        let mut pred = [0i32; 4];
        let mut eobrun = 0u32;
        let mut scratch: [i16; 64];
        let one = scan.comps.len() == 1;
        let (units_w, units_h) = if one {
            f.scan_blocks(&f.comps[scan.comps[0].0])
        } else {
            f.mcus()
        };
        let total = units_w * units_h;
        let mut done_in_interval = 0;
        for unit in 0..total {
            if scan.restart > 0 && done_in_interval == scan.restart {
                bits.restart();
                pred = [0; 4];
                eobrun = 0;
                done_in_interval = 0;
            }
            done_in_interval += 1;
            let (ux, uy) = (unit % units_w, unit / units_w);
            for &(ci, td, ta) in &scan.comps {
                let c = &f.comps[ci];
                let (bh, bv) = if one { (1, 1) } else { (c.h as u32, c.v as u32) };
                for by in 0..bv {
                    for bx in 0..bh {
                        let (x, y) = (ux * bh + bx, uy * bv + by);
                        let reg = &regions[ci];
                        let block: &mut [i16; 64] = if x >= reg.x && y >= reg.y && x - reg.x < reg.w && y - reg.y < reg.h {
                            &mut coefs[ci][((y - reg.y) * reg.w + (x - reg.x)) as usize]
                        } else {
                            scratch = [0; 64];
                            &mut scratch
                        };
                        if !p.progressive {
                            let dc = scan.dc[td as usize].as_ref()?;
                            let ac = scan.ac[ta as usize].as_ref()?;
                            let s = bits.decode(dc)?;
                            pred[ci] += bits.extend(s);
                            block[0] = pred[ci] as i16;
                            let mut k = 1;
                            while k < 64 {
                                let rs = bits.decode(ac)?;
                                let (r, s) = (rs >> 4, rs & 15);
                                if s == 0 {
                                    if r == 15 {
                                        k += 16;
                                        continue;
                                    }
                                    break;
                                }
                                k += r as usize;
                                if k > 63 {
                                    return None;
                                }
                                block[ZIGZAG[k]] = bits.extend(s) as i16;
                                k += 1;
                            }
                        } else if scan.ss == 0 {
                            if scan.ah == 0 {
                                let dc = scan.dc[td as usize].as_ref()?;
                                let s = bits.decode(dc)?;
                                pred[ci] += bits.extend(s);
                                block[0] = (pred[ci] << scan.al) as i16;
                            } else if bits.bit() {
                                block[0] |= 1 << scan.al;
                            }
                        } else {
                            let ac = scan.ac[ta as usize].as_ref()?;
                            if scan.ah == 0 {
                                ac_first(&mut bits, ac, block, scan, &mut eobrun)?;
                            } else {
                                ac_refine(&mut bits, ac, block, scan, &mut eobrun)?;
                            }
                        }
                    }
                }
            }
        }
    }
    Some(coefs)
}

fn ac_first(bits: &mut Bits, ac: &Huff, block: &mut [i16; 64], scan: &Scan, eobrun: &mut u32) -> Option<()> {
    if *eobrun > 0 {
        *eobrun -= 1;
        return Some(());
    }
    let mut k = scan.ss as usize;
    while k <= scan.se as usize {
        let rs = bits.decode(ac)?;
        let (r, s) = (rs >> 4, rs & 15);
        if s == 0 {
            if r < 15 {
                *eobrun = (1 << r) - 1;
                if r > 0 {
                    *eobrun += bits.bits(r as u32);
                }
                break;
            }
            k += 16;
            continue;
        }
        k += r as usize;
        if k > 63 {
            return None;
        }
        block[ZIGZAG[k]] = (bits.extend(s) << scan.al) as i16;
        k += 1;
    }
    Some(())
}

fn ac_refine(bits: &mut Bits, ac: &Huff, block: &mut [i16; 64], scan: &Scan, eobrun: &mut u32) -> Option<()> {
    let p1 = 1i16 << scan.al;
    let m1 = -1i16 << scan.al;
    let se = scan.se as usize;
    let mut k = scan.ss as usize;
    let refine = |bits: &mut Bits, c: &mut i16| {
        if *c != 0 && bits.bit() && (*c & p1) == 0 {
            *c += if *c >= 0 { p1 } else { m1 };
        }
    };
    if *eobrun == 0 {
        while k <= se {
            let rs = bits.decode(ac)?;
            let mut r = (rs >> 4) as i32;
            let s = rs & 15;
            let mut value = 0i16;
            if s != 0 {
                value = if bits.bit() { p1 } else { m1 };
            } else if r != 15 {
                *eobrun = 1 << r;
                if r > 0 {
                    *eobrun += bits.bits(r as u32);
                }
                break;
            }
            while k <= se {
                let z = ZIGZAG[k];
                if block[z] != 0 {
                    refine(bits, &mut block[z]);
                } else {
                    if r == 0 {
                        break;
                    }
                    r -= 1;
                }
                k += 1;
            }
            if value != 0 {
                if k > se {
                    return None;
                }
                block[ZIGZAG[k]] = value;
            }
            k += 1;
        }
    }
    if *eobrun > 0 {
        while k <= se {
            refine(bits, &mut block[ZIGZAG[k]]);
            k += 1;
        }
        *eobrun -= 1;
    }
    Some(())
}

/// Bits a value needs (JPEG's "category").
fn size_of(v: i32) -> u8 {
    (32 - v.unsigned_abs().leading_zeros()) as u8
}

/// Huffman code lengths for symbol counts (ITU T.81 Annex K.2), at most 16
/// bits, no code made only of ones: (counts per length, symbols in order).
fn build_table(freq: &[u64; 256]) -> ([u8; 16], Vec<u8>) {
    if freq.iter().all(|&n| n == 0) {
        return ([0; 16], Vec::new());
    }
    let mut f: Vec<u64> = freq.to_vec();
    f.push(1); // the reserved code
    let n = f.len();
    let mut size = vec![0usize; n];
    let mut others = vec![usize::MAX; n];
    loop {
        // The two smallest counts (ties: the larger symbol), as libjpeg does.
        let mut c1: Option<usize> = None;
        for i in 0..n {
            if f[i] > 0 && c1.is_none_or(|c| f[i] <= f[c]) {
                c1 = Some(i);
            }
        }
        let mut c2: Option<usize> = None;
        for i in 0..n {
            if f[i] > 0 && Some(i) != c1 && c2.is_none_or(|c| f[i] <= f[c]) {
                c2 = Some(i);
            }
        }
        let (Some(c1), Some(c2)) = (c1, c2) else { break };
        f[c1] += f[c2];
        f[c2] = 0;
        let mut c = c1;
        size[c] += 1;
        while others[c] != usize::MAX {
            c = others[c];
            size[c] += 1;
        }
        others[c] = c2;
        let mut c = c2;
        size[c] += 1;
        while others[c] != usize::MAX {
            c = others[c];
            size[c] += 1;
        }
    }
    let longest = size.iter().copied().max().unwrap_or(0).max(17);
    let mut bits = vec![0u32; longest + 1];
    for &s in &size {
        if s > 0 {
            bits[s] += 1;
        }
    }
    // Limit to 16 bits (Annex K.3).
    let mut i = longest;
    while i > 16 {
        while bits[i] > 0 {
            let mut j = i - 2;
            while bits[j] == 0 {
                j -= 1;
            }
            bits[i] -= 2;
            bits[i - 1] += 1;
            bits[j + 1] += 2;
            bits[j] -= 1;
        }
        i -= 1;
    }
    // Take away the reserved code (one of the longest).
    let mut i = 16;
    while bits[i] == 0 {
        i -= 1;
    }
    bits[i] -= 1;
    let mut counts = [0u8; 16];
    for len in 1..=16 {
        counts[len - 1] = bits[len] as u8;
    }
    // Symbols by their first code size (shortest first), then by value; the
    // counts above say how many get each final length.
    let mut values = Vec::new();
    for len in 1..=longest {
        for (sym, &s) in size.iter().enumerate().take(256) {
            if s == len {
                values.push(sym as u8);
            }
        }
    }
    (counts, values)
}

/// Encoding table: symbol -> (code, length).
fn codes(counts: &[u8; 16], values: &[u8]) -> [(u16, u8); 256] {
    let mut out = [(0u16, 0u8); 256];
    let mut code = 0u16;
    let mut k = 0;
    for len in 1..=16u8 {
        for _ in 0..counts[len as usize - 1] {
            out[values[k] as usize] = (code, len);
            code += 1;
            k += 1;
        }
        code <<= 1;
    }
    out
}

struct Writer {
    out: Vec<u8>,
    acc: u32,
    count: u32,
}

impl Writer {
    fn put(&mut self, value: u32, len: u8) {
        if len == 0 {
            return;
        }
        self.acc = (self.acc << len) | (value & ((1 << len) - 1));
        self.count += len as u32;
        while self.count >= 8 {
            let byte = (self.acc >> (self.count - 8)) as u8;
            self.out.push(byte);
            if byte == 0xFF {
                self.out.push(0);
            }
            self.count -= 8;
        }
        self.acc &= (1 << self.count) - 1;
    }
    fn finish(&mut self) {
        if self.count > 0 {
            let pad = 8 - self.count;
            self.put((1 << pad) - 1, pad as u8);
        }
    }
}

/// Goes through every block of the new picture in scan order and calls
/// `each(component, block)`.
fn each_block(f: &Frame, planes: &[Vec<[i16; 64]>], mut each: impl FnMut(usize, &[i16; 64])) {
    if f.comps.len() == 1 {
        for b in &planes[0] {
            each(0, b);
        }
        return;
    }
    let (mw, mh) = f.mcus();
    for my in 0..mh {
        for mx in 0..mw {
            for (ci, c) in f.comps.iter().enumerate() {
                let w = f.blocks_w(c);
                for by in 0..c.v as u32 {
                    for bx in 0..c.h as u32 {
                        let (x, y) = (mx * c.h as u32 + bx, my * c.v as u32 + by);
                        each(ci, &planes[ci][(y * w + x) as usize]);
                    }
                }
            }
        }
    }
}

/// The symbols of one block (DC category, then AC run/size pairs) with
/// their extra bits, the DC difference worked out from `pred`.
fn symbols(block: &[i16; 64], pred: &mut i32, mut out: impl FnMut(bool, u8, i32)) {
    let dc = block[0] as i32;
    let diff = dc - *pred;
    *pred = dc;
    out(true, size_of(diff), diff);
    let mut run = 0u8;
    for &z in &ZIGZAG[1..] {
        let v = block[z] as i32;
        if v == 0 {
            run += 1;
            continue;
        }
        while run > 15 {
            out(false, 0xF0, 0);
            run -= 16;
        }
        let s = size_of(v);
        out(false, (run << 4) | s, v);
        run = 0;
    }
    if run > 0 {
        out(false, 0x00, 0);
    }
}

fn encode(bytes: &[u8], p: &Parsed, f: &Frame, planes: &[Vec<[i16; 64]>]) -> Option<Vec<u8>> {
    // Table 0 for the first component, 1 for the others.
    let table_of = |ci: usize| if ci == 0 { 0 } else { 1 };
    let mut freq = [[0u64; 256]; 4]; // DC0, DC1, AC0, AC1
    let mut preds = [0i32; 4];
    each_block(f, planes, |ci, block| {
        let t = table_of(ci);
        symbols(block, &mut preds[ci], |dc, sym, _| freq[if dc { t } else { 2 + t }][sym as usize] += 1);
    });
    let used: Vec<bool> = (0..4).map(|i| freq[i].iter().any(|&n| n > 0)).collect();
    let tables: Vec<([u8; 16], Vec<u8>)> = freq.iter().map(build_table).collect();
    let enc: Vec<[(u16, u8); 256]> = tables.iter().map(|(c, v)| codes(c, v)).collect();
    // Every symbol needs a code.
    for i in 0..4 {
        for s in 0..256 {
            if freq[i][s] > 0 && enc[i][s].1 == 0 {
                return None;
            }
        }
    }
    let mut out = Vec::with_capacity(bytes.len() / 2);
    out.extend_from_slice(&[0xFF, 0xD8]);
    for &(s, e) in &p.keep {
        out.extend_from_slice(&bytes[s..e]);
    }
    // The frame header.
    let n = f.comps.len();
    let mut sof = vec![8u8];
    sof.extend_from_slice(&(u16::try_from(f.height).ok()?).to_be_bytes());
    sof.extend_from_slice(&(u16::try_from(f.width).ok()?).to_be_bytes());
    sof.push(n as u8);
    for c in &f.comps {
        let (h, v) = if n == 1 { (1, 1) } else { (c.h, c.v) };
        sof.extend_from_slice(&[c.id, (h << 4) | v, c.tq]);
    }
    segment(&mut out, if p.wide_tables { 0xC1 } else { 0xC0 }, &sof);
    // The Huffman tables made for it.
    let mut dht = Vec::new();
    for (i, (counts, values)) in tables.iter().enumerate() {
        if !used[i] {
            continue;
        }
        let class = if i < 2 { 0u8 } else { 1u8 };
        dht.push((class << 4) | (i % 2) as u8);
        dht.extend_from_slice(counts);
        dht.extend_from_slice(values);
    }
    segment(&mut out, 0xC4, &dht);
    let mut sos = vec![n as u8];
    for (ci, c) in f.comps.iter().enumerate() {
        let t = table_of(ci) as u8;
        sos.extend_from_slice(&[c.id, (t << 4) | t]);
    }
    sos.extend_from_slice(&[0, 63, 0]);
    segment(&mut out, 0xDA, &sos);
    let mut w = Writer { out, acc: 0, count: 0 };
    let mut preds = [0i32; 4];
    each_block(f, planes, |ci, block| {
        let t = table_of(ci);
        symbols(block, &mut preds[ci], |dc, sym, value| {
            let (code, len) = enc[if dc { t } else { 2 + t }][sym as usize];
            w.put(code as u32, len);
            let s = if dc { sym } else { sym & 15 };
            if s > 0 {
                let v = if value < 0 { value - 1 } else { value };
                w.put(v as u32, s);
            }
        });
    });
    w.finish();
    let mut out = w.out;
    out.extend_from_slice(&[0xFF, 0xD9]);
    Some(out)
}

fn segment(out: &mut Vec<u8>, marker: u8, body: &[u8]) {
    out.extend_from_slice(&[0xFF, marker]);
    out.extend_from_slice(&((body.len() + 2) as u16).to_be_bytes());
    out.extend_from_slice(body);
}

/// A part of the UPRIGHT (shown) picture as the stored picture's part, for
/// an EXIF orientation (1-8) and the stored size.
pub fn shown_to_stored(orientation: u8, stored: (u32, u32), part: (u32, u32, u32, u32)) -> (u32, u32, u32, u32) {
    map_rect(inverse(orientation), (shown_size(orientation, stored), stored), part)
}

/// A part of the stored picture as a part of the upright (shown) picture.
pub fn stored_to_shown(orientation: u8, stored: (u32, u32), part: (u32, u32, u32, u32)) -> (u32, u32, u32, u32) {
    map_rect(orientation, (stored, shown_size(orientation, stored)), part)
}

fn shown_size(orientation: u8, (w, h): (u32, u32)) -> (u32, u32) {
    if orientation >= 5 { (h, w) } else { (w, h) }
}

fn inverse(orientation: u8) -> u8 {
    match orientation {
        6 => 8,
        8 => 6,
        o => o,
    }
}

/// Maps a pixel rectangle through `raw_to_shown(orientation)` from a
/// picture of size `sizes.0` to one of size `sizes.1`.
fn map_rect(orientation: u8, sizes: ((u32, u32), (u32, u32)), (l, t, r, b): (u32, u32, u32, u32)) -> (u32, u32, u32, u32) {
    let ((fw, fh), (tw, th)) = sizes;
    let corner = |x: u32, y: u32| {
        let (s, t) = crate::image::raw_to_shown(orientation, x as f64 / fw as f64, y as f64 / fh as f64);
        ((s * tw as f64).round() as u32, (t * th as f64).round() as u32)
    };
    let (a, c) = (corner(l, t), corner(r, b));
    (a.0.min(c.0), a.1.min(c.1), a.0.max(c.0), a.1.max(c.1))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A gray or colour JPEG with plenty of detail.
    fn jpeg(w: u32, h: u32, color: image::ExtendedColorType) -> Vec<u8> {
        let n = if color == image::ExtendedColorType::L8 { 1 } else { 3 };
        let mut px = Vec::new();
        for y in 0..h {
            for x in 0..w {
                for c in 0..n {
                    px.push(((x * 7 + y * 13 + c * 50) ^ (x * y)) as u8);
                }
            }
        }
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85).encode(&px, w, h, color).unwrap();
        out
    }

    fn pixels(bytes: &[u8]) -> image::DynamicImage {
        image::load_from_memory_with_format(bytes, image::ImageFormat::Jpeg).unwrap()
    }

    #[test]
    fn a_gray_jpeg_is_cut_without_changing_a_single_pixel() {
        let src = jpeg(100, 70, image::ExtendedColorType::L8);
        let (cut_bytes, kept) = cut(&src, (19, 10, 83, 61), false).unwrap();
        assert_eq!(kept, (16, 8, 83, 61), "left/top move to the 8-pixel grid, right/bottom stay");
        let a = pixels(&src).to_luma8();
        let b = pixels(&cut_bytes).to_luma8();
        assert_eq!((b.width(), b.height()), (67, 53));
        for y in 0..53 {
            for x in 0..67 {
                assert_eq!(a.get_pixel(x + 16, y + 8), b.get_pixel(x, y), "({x}, {y})");
            }
        }
        // Exact: off the grid = no.
        assert!(cut(&src, (19, 10, 83, 61), true).is_none());
        assert_eq!(cut(&src, (16, 8, 83, 61), true).unwrap().1, (16, 8, 83, 61));
    }

    #[test]
    fn a_colour_jpeg_keeps_its_pixels_inside_the_cut() {
        let src = jpeg(120, 90, image::ExtendedColorType::Rgb8);
        let (cut_bytes, kept) = cut(&src, (40, 33, 101, 77), false).unwrap();
        let (gw, gh) = grid(&src).unwrap();
        assert_eq!((kept.0 % gw, kept.1 % gh), (0, 0));
        let a = pixels(&src).to_rgb8();
        let b = pixels(&cut_bytes).to_rgb8();
        assert_eq!((b.width(), b.height()), (101 - kept.0, 77 - kept.1));
        // Inside (away from the cut edges, where colour smoothing looks at
        // neighbours) the pixels are the same.
        let mut worst = 0;
        for y in 2..b.height() - 2 {
            for x in 2..b.width() - 2 {
                let (p, q) = (a.get_pixel(x + kept.0, y + kept.1), b.get_pixel(x, y));
                for c in 0..3 {
                    worst = worst.max((p[c] as i32 - q[c] as i32).abs());
                }
            }
        }
        assert_eq!(worst, 0);
        // The whole picture cut to itself decodes the same.
        let (whole, _) = cut(&src, (0, 0, 120, 90), false).unwrap();
        assert_eq!(pixels(&whole).to_rgb8(), a);
    }

    #[test]
    fn a_progressive_jpeg_is_read_too() {
        // A small progressive colour JPEG (made by Pillow, 4:2:0).
        let src = include_bytes!("../tests/progressive.jpg");
        let (cut_bytes, kept) = cut(src, (17, 9, 40, 30), false).unwrap();
        assert_eq!(kept, (16, 0, 40, 30));
        let a = pixels(src).to_rgb8();
        let b = pixels(&cut_bytes).to_rgb8();
        let mut worst = 0;
        for y in 2..b.height() - 2 {
            for x in 2..b.width() - 2 {
                let (p, q) = (a.get_pixel(x + kept.0, y + kept.1), b.get_pixel(x, y));
                for c in 0..3 {
                    worst = worst.max((p[c] as i32 - q[c] as i32).abs());
                }
            }
        }
        assert_eq!(worst, 0);
    }

    #[test]
    fn parts_map_through_the_orientation_and_back() {
        for o in 1..=8 {
            let stored = (100, 60);
            let part = (10, 5, 40, 20);
            let s = stored_to_shown(o, stored, part);
            assert_eq!(shown_to_stored(o, stored, s), part, "orientation {o}");
        }
        // Turned a quarter to the right (6): the stored top is the shown right.
        assert_eq!(stored_to_shown(6, (100, 60), (0, 0, 100, 10)), (50, 0, 60, 100));
    }
}
