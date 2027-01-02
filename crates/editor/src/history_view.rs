//! The version history as a list (no drawing): the line the document is on,
//! newest first; where other lines start, one row that unfolds into them.
//! So any number of lines fits: the list only gets longer, never wider.
//! Or as a graph (`graph`): up to five lines side by side, the others folded
//! the same way.

use document::describe::Did;
use document::history::{History, Version};
use document::model::Id;
use std::collections::{BTreeMap, HashSet};

/// Steps of the same kind this close together (seconds) share a row.
const TOGETHER: u64 = 120;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Filter {
    #[default]
    All,
    /// What was done on one canvas.
    Canvas(Id),
    Named,
}

/// Something that can be unfolded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Fold {
    /// The steps like this one right before it.
    Same(u64),
    /// The other lines that start at this version.
    Lines(u64),
    /// The rest of the line that ends here.
    Line(u64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row {
    /// The day of the rows below (seconds since 1970 of one of them).
    Day(u64),
    /// `more`: this many further steps are folded into it (or shown below
    /// it, unfolded).
    Version { id: u64, depth: usize, fold: Option<(Fold, bool)>, more: usize },
    /// Other lines start at the version below.
    Lines { at: u64, depth: usize, count: usize, open: bool },
}

struct Tree<'a> {
    versions: &'a BTreeMap<u64, Version>,
    after: BTreeMap<u64, Vec<u64>>,
    history: &'a History,
    open: &'a HashSet<Fold>,
}

impl Tree<'_> {
    /// The way on from a version: where it was last left, else the newest.
    fn on(&self, id: u64) -> Option<u64> {
        let after = self.after.get(&id)?;
        self.history.next_of(id).filter(|n| after.contains(n)).or(after.last().copied())
    }

    /// A line from a version to its end.
    fn line(&self, from: u64) -> Vec<u64> {
        let mut line = vec![from];
        while let Some(next) = self.on(line[line.len() - 1]) {
            line.push(next);
        }
        line
    }

    fn alone(&self, id: u64) -> bool {
        let v = &self.versions[&id];
        v.name.is_some() || id == self.history.here() || self.after.get(&id).is_some_and(|a| a.len() > 1) || v.what.did == Did::Start
    }

    /// The steps like the one at `i` of a line right before it: where they
    /// begin.
    fn same_before(&self, line: &[u64], i: usize) -> usize {
        let mut first = i;
        if self.alone(line[i]) {
            return first;
        }
        let v = &self.versions[&line[i]];
        while first > 0 {
            let (b, last) = (&self.versions[&line[first - 1]], &self.versions[&line[first]]);
            let same = b.what.did == v.what.did && b.what.kind == v.what.kind && b.canvas.as_ref().map(|c| c.0) == v.canvas.as_ref().map(|c| c.0);
            if !same || self.alone(b.id) || last.time.saturating_sub(b.time) > TOGETHER {
                break;
            }
            first -= 1;
        }
        first
    }

    /// The rows of a line (given oldest first), newest first.
    fn rows(&self, line: &[u64], depth: usize, out: &mut Vec<Row>) {
        let mut i = line.len();
        while i > 0 {
            i -= 1;
            let id = line[i];
            // The other lines that start here (above it: they are newer).
            let on = line.get(i + 1).copied().or_else(|| self.on(id));
            let others: Vec<u64> = self.after.get(&id).into_iter().flatten().copied().filter(|o| Some(*o) != on).collect();
            if !others.is_empty() {
                let open = self.open.contains(&Fold::Lines(id));
                out.push(Row::Lines { at: id, depth, count: others.len(), open });
                if open {
                    for start in others.into_iter().rev() {
                        self.folded_line(&self.line(start), depth + 1, out);
                    }
                }
            }
            let first = self.same_before(line, i);
            let more = i - first;
            let fold = Fold::Same(id);
            let open = self.open.contains(&fold);
            out.push(Row::Version { id, depth, fold: (more > 0).then_some((fold, open)), more });
            if open {
                out.extend(line[first..i].iter().rev().map(|&id| Row::Version { id, depth: depth + 1, fold: None, more: 0 }));
            }
            i = first;
        }
    }

    /// Another line: its end, unfolding into the rest.
    fn folded_line(&self, line: &[u64], depth: usize, out: &mut Vec<Row>) {
        let Some((&end, rest)) = line.split_last() else { return };
        let fold = Fold::Line(end);
        let open = !rest.is_empty() && self.open.contains(&fold);
        out.push(Row::Version { id: end, depth, fold: (!rest.is_empty()).then_some((fold, open)), more: rest.len() });
        if open {
            self.rows(rest, depth + 1, out);
        }
    }
}

fn tree<'a>(history: &'a History, open: &'a HashSet<Fold>) -> Tree<'a> {
    let versions = history.versions();
    let mut after: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    for v in versions.values() {
        if let Some(from) = v.from.filter(|f| versions.contains_key(f)) {
            after.entry(from).or_default().push(v.id);
        }
    }
    Tree { versions, after, history, open }
}

impl Tree<'_> {
    /// The line the document is on, from the very first version to its end.
    fn main_line(&self) -> Vec<u64> {
        let here = self.history.here();
        let mut line = vec![here];
        while let Some(before) = self.versions.get(&line[line.len() - 1]).and_then(|v| v.from).filter(|f| self.versions.contains_key(f)) {
            line.push(before);
        }
        line.reverse();
        line.pop();
        line.append(&mut self.line(here));
        line
    }

    /// Where lines start whose beginning was cleared or thinned away.
    fn other_roots(&self, root: u64) -> Vec<u64> {
        self.versions.values().filter(|v| v.id != root && v.from.is_none_or(|f| !self.versions.contains_key(&f))).map(|v| v.id).collect()
    }
}

/// The list's rows, top to bottom. With a filter: every version it lets
/// through, of all lines, newest first.
pub fn rows(history: &History, filter: Filter, open: &HashSet<Fold>) -> Vec<Row> {
    let versions = history.versions();
    let mut out = Vec::new();
    if filter == Filter::All {
        let tree = tree(history, open);
        let line = tree.main_line();
        tree.rows(&line, 0, &mut out);
        for start in tree.other_roots(line[0]).into_iter().rev() {
            tree.folded_line(&tree.line(start), 1, &mut out);
        }
    } else {
        let through = |v: &&Version| match filter {
            Filter::Canvas(id) => v.canvas.as_ref().is_some_and(|c| c.0 == id),
            _ => v.name.is_some(),
        };
        let mut list: Vec<&Version> = versions.values().filter(through).collect();
        list.sort_by_key(|v| std::cmp::Reverse((v.time, v.id)));
        out.extend(list.into_iter().map(|v| Row::Version { id: v.id, depth: 0, fold: None, more: 0 }));
    }
    with_days(out, versions)
}

/// A line for each day, among the rows of the outermost line.
fn with_days(out: Vec<Row>, versions: &BTreeMap<u64, Version>) -> Vec<Row> {
    let mut days: Vec<Option<u64>> = vec![None; out.len()];
    // (The row for other lines belongs to the version below them.)
    let mut below = None;
    for (i, row) in out.iter().enumerate().rev() {
        match row {
            Row::Version { id, depth: 0, .. } => {
                below = versions.get(id).map(|v| v.time);
                days[i] = below;
            }
            Row::Lines { depth: 0, .. } => days[i] = below,
            _ => {}
        }
    }
    let (mut with_days, mut day) = (Vec::with_capacity(out.len() + 8), None);
    for (row, time) in out.into_iter().zip(days) {
        if let Some(time) = time {
            let date = local(time).date();
            if day != Some(date) {
                day = Some(date);
                with_days.push(Row::Day(time));
            }
        }
        with_days.push(row);
    }
    with_days
}

/// At most this many lines run side by side in the graph; the others are
/// folded into a row where they start.
pub const LANES: usize = 5;

/// What the graph shows beside a row; each bit of a number is a lane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Lanes {
    /// The lane of the row's own version.
    pub dot: Option<usize>,
    /// Lines going on upwards and downwards from the row's middle.
    pub up: u8,
    pub down: u8,
    /// Lines that start at this row's version: they bend into its dot.
    pub joins: u8,
}

/// The history as a graph: every version newest first, each on the lane of
/// its line (0: the line the document is on). Gives the rows, what is drawn
/// beside each, and how many lanes are used.
pub fn graph(history: &History, open: &HashSet<Fold>) -> (Vec<Row>, Vec<Lanes>, usize) {
    struct Line {
        members: Vec<u64>,
        from: u64,
        lane: usize,
    }
    let tree = tree(history, open);
    let mut shown: Vec<Line> = Vec::new();
    // Lines waiting for a lane, the one changed last first.
    let mut waiting = std::collections::BinaryHeap::new();
    let mut folded: BTreeMap<u64, Vec<Vec<u64>>> = BTreeMap::new();
    // Which stretches (from, to] of versions each lane holds.
    let mut taken: Vec<BTreeMap<u64, u64>> = vec![BTreeMap::new(); LANES];
    let offer = |line: &[u64], waiting: &mut std::collections::BinaryHeap<(u64, u64, Vec<u64>)>| {
        for (i, id) in line.iter().enumerate() {
            let on = line.get(i + 1);
            for start in tree.after.get(id).into_iter().flatten().filter(|s| Some(*s) != on) {
                let other = tree.line(*start);
                waiting.push((other[other.len() - 1], *id, other));
            }
        }
    };
    let main = tree.main_line();
    for start in tree.other_roots(main[0]) {
        let line = tree.line(start);
        waiting.push((line[line.len() - 1], 0, line));
    }
    offer(&main, &mut waiting);
    shown.push(Line { members: main, from: 0, lane: 0 });
    while let Some((end, from, members)) = waiting.pop() {
        // (A line with no beginning left takes its room from its first version.)
        let start = if from == 0 { members[0] - 1 } else { from };
        let free = (1..LANES).find(|&l| taken[l].range(..end).next_back().is_none_or(|(_, to)| *to <= start));
        let Some(lane) = free else {
            folded.entry(from).or_default().push(members);
            continue;
        };
        taken[lane].insert(start, end);
        offer(&members, &mut waiting);
        shown.push(Line { members, from, lane });
    }
    // The rows: every version on a lane, quick steps of one kind together.
    let mut list: Vec<(u64, Option<(Fold, bool)>, usize)> = Vec::new();
    for line in &shown {
        let mut i = line.members.len();
        while i > 0 {
            i -= 1;
            let first = tree.same_before(&line.members, i);
            let (id, more) = (line.members[i], i - first);
            let fold = Fold::Same(id);
            let open = more > 0 && open.contains(&fold);
            list.push((id, (more > 0).then_some((fold, open)), more));
            if open {
                list.extend(line.members[first..i].iter().map(|id| (*id, None, 0)));
            }
            i = first;
        }
    }
    list.sort_unstable_by_key(|r| std::cmp::Reverse(r.0));
    let mut out = Vec::with_capacity(list.len() + folded.len());
    let more_lines = |at: u64, lines: &[Vec<u64>], out: &mut Vec<Row>| {
        let open = open.contains(&Fold::Lines(at));
        out.push(Row::Lines { at, depth: 0, count: lines.len(), open });
        if open {
            lines.iter().for_each(|l| tree.folded_line(l, 1, out));
        }
    };
    for (id, fold, more) in list {
        if let Some(lines) = folded.get(&id) {
            more_lines(id, lines, &mut out);
        }
        out.push(Row::Version { id, depth: 0, fold, more });
    }
    if let Some(lines) = folded.get(&0) {
        more_lines(0, lines, &mut out);
    }
    let out = with_days(out, tree.versions);
    // The lines beside them.
    let at: std::collections::HashMap<u64, usize> = out.iter().enumerate().filter_map(|(i, r)| if let Row::Version { id, depth: 0, .. } = r { Some((*id, i)) } else { None }).collect();
    let mut lanes = vec![Lanes::default(); out.len()];
    for line in &shown {
        let bit = 1u8 << line.lane;
        let Some(&top) = at.get(&line.members[line.members.len() - 1]) else { continue };
        let mut last = top;
        for i in line.members.iter().filter_map(|m| at.get(m)) {
            lanes[*i].dot = Some(line.lane);
            last = last.max(*i);
        }
        let join = at.get(&line.from).copied();
        let bottom = join.unwrap_or(last);
        for (i, l) in lanes.iter_mut().enumerate().take(bottom + 1).skip(top) {
            if Some(i) == join {
                l.joins |= bit;
                continue;
            }
            if i > top {
                l.up |= bit;
            }
            if i < bottom {
                l.down |= bit;
            }
        }
    }
    let used = shown.iter().map(|l| l.lane + 1).max().unwrap_or(1);
    (out, lanes, used)
}

/// A moment on this computer's clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Local {
    pub year: i32,
    /// 1 to 12.
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
}

impl Local {
    pub fn date(self) -> (i32, u32, u32) {
        (self.year, self.month, self.day)
    }
}

/// Seconds since 1970 as this computer's date and time of day.
pub fn local(time: u64) -> Local {
    #[cfg(unix)]
    {
        let seconds = time as libc::time_t;
        // SAFETY: both point to values that live through the call, and
        // `localtime_r` writes only into the second.
        let tm = unsafe {
            let mut tm: libc::tm = std::mem::zeroed();
            (!libc::localtime_r(&seconds, &mut tm).is_null()).then_some(tm)
        };
        if let Some(tm) = tm {
            return Local { year: tm.tm_year + 1900, month: tm.tm_mon as u32 + 1, day: tm.tm_mday as u32, hour: tm.tm_hour as u32, minute: tm.tm_min as u32 };
        }
    }
    utc(time)
}

/// The same in world time (the days of the calendar counted in 400-year
/// turns from 1 March 0000).
fn utc(time: u64) -> Local {
    let days = (time / 86_400) as i64 + 719_468;
    let (era, of_era) = (days.div_euclid(146_097), days.rem_euclid(146_097));
    let year_of_era = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let day_of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let m = (5 * day_of_year + 2) / 153;
    let month = if m < 10 { m + 3 } else { m - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    Local { year: year as i32, month: month as u32, day: (day_of_year - (153 * m + 2) / 5 + 1) as u32, hour: (time / 3600 % 24) as u32, minute: (time / 60 % 60) as u32 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use document::describe::What;

    fn version(id: u64, from: Option<u64>, time: u64, did: Did) -> Version {
        Version { id, from, time, what: What { did, kind: None, count: 1 }, canvas: None, name: None, state: None }
    }

    fn ids(rows: &[Row]) -> Vec<(u64, usize, usize)> {
        rows.iter().filter_map(|r| if let Row::Version { id, depth, more, .. } = r { Some((*id, *depth, *more)) } else { None }).collect()
    }

    #[test]
    fn the_list_shows_one_line_and_unfolds_the_others() {
        // 1 - 2 - 3 - 4 (here), and from 2 the lines 5 - 6 and 7.
        let noon = 1_798_545_600;
        let list = vec![
            version(1, None, noon, Did::Start),
            version(2, Some(1), noon + 10, Did::Added),
            version(5, Some(2), noon + 20, Did::Typed),
            version(6, Some(5), noon + 30, Did::Look),
            version(7, Some(2), noon + 40, Did::Deleted),
            version(8, Some(2), noon + 50, Did::Moved),
            version(9, Some(8), noon + 60, Did::Moved),
            version(10, Some(9), noon + 70, Did::Resized),
        ];
        let h = History::from_file(list, Some(10), 10);
        let mut open = HashSet::new();
        let shown = rows(&h, Filter::All, &open);
        // The two moves share a row.
        assert_eq!(ids(&shown), [(10, 0, 0), (9, 0, 1), (2, 0, 0), (1, 0, 0)]);
        assert!(shown.contains(&Row::Lines { at: 2, depth: 0, count: 2, open: false }));
        assert_eq!(shown.iter().filter(|r| matches!(r, Row::Day(_))).count(), 1);
        open.insert(Fold::Lines(2));
        assert_eq!(ids(&rows(&h, Filter::All, &open)), [(10, 0, 0), (9, 0, 1), (7, 1, 0), (6, 1, 1), (2, 0, 0), (1, 0, 0)]);
        open.extend([Fold::Line(6), Fold::Same(9)]);
        assert_eq!(ids(&rows(&h, Filter::All, &open)), [(10, 0, 0), (9, 0, 1), (8, 1, 0), (7, 1, 0), (6, 1, 1), (5, 2, 0), (2, 0, 0), (1, 0, 0)]);
        assert!(rows(&h, Filter::Named, &open).is_empty());
    }

    #[test]
    fn many_lines_stay_one_row() {
        let mut list = vec![version(1, None, 100, Did::Start)];
        list.extend((2..20_000).map(|id| version(id, Some(1), 100 + id, Did::Moved)));
        let h = History::from_file(list, Some(5), 19_999);
        let shown = rows(&h, Filter::All, &HashSet::new());
        assert_eq!(ids(&shown), [(5, 0, 0), (1, 0, 0)]);
        assert!(shown.contains(&Row::Lines { at: 1, depth: 0, count: 19_997, open: false }));
        assert_eq!(rows(&h, Filter::All, &HashSet::from([Fold::Lines(1)])).len(), 19_997 + 4);
    }

    fn graph_ids(rows: &[Row], lanes: &[Lanes]) -> Vec<(u64, usize)> {
        rows.iter().zip(lanes).filter_map(|(r, l)| if let Row::Version { id, .. } = r { Some((*id, l.dot?)) } else { None }).collect()
    }

    #[test]
    fn the_graph_puts_each_line_on_its_lane() {
        // 1 - 2 - 5 (here); 2 - 3 - 4; 5 is the newest.
        let list = vec![
            version(1, None, 1000, Did::Start),
            version(2, Some(1), 1010, Did::Added),
            version(3, Some(2), 1020, Did::Typed),
            version(4, Some(3), 1030, Did::Look),
            version(5, Some(2), 1040, Did::Deleted),
        ];
        let h = History::from_file(list, Some(5), 5);
        let (rows, lanes, used) = graph(&h, &HashSet::new());
        assert_eq!((graph_ids(&rows, &lanes), used), (vec![(5, 0), (4, 1), (3, 1), (2, 0), (1, 0)], 2));
        // (Row 0 is the day.)
        assert_eq!(lanes[0], Lanes::default());
        assert_eq!(lanes[1], Lanes { dot: Some(0), up: 0, down: 1, joins: 0 });
        assert_eq!(lanes[2], Lanes { dot: Some(1), up: 1, down: 3, joins: 0 });
        assert_eq!(lanes[3], Lanes { dot: Some(1), up: 3, down: 3, joins: 0 });
        assert_eq!(lanes[4], Lanes { dot: Some(0), up: 1, down: 1, joins: 2 });
        assert_eq!(lanes[5], Lanes { dot: Some(0), up: 1, down: 0, joins: 0 });
    }

    #[test]
    fn more_lines_than_lanes_are_folded_and_open() {
        let mut list = vec![version(1, None, 100, Did::Start)];
        list.extend((2..20_000).map(|id| version(id, Some(1), 100 + id, Did::Moved)));
        let h = History::from_file(list, Some(5), 19_999);
        let (rows, lanes, used) = graph(&h, &HashSet::new());
        assert_eq!(used, LANES);
        assert_eq!(graph_ids(&rows, &lanes), [(19_999, 1), (19_998, 2), (19_997, 3), (19_996, 4), (5, 0), (1, 0)]);
        assert!(rows.contains(&Row::Lines { at: 1, depth: 0, count: 19_993, open: false }));
        let (rows, _, _) = graph(&h, &HashSet::from([Fold::Lines(1)]));
        assert_eq!(rows.iter().filter(|r| matches!(r, Row::Version { .. })).count(), 19_999);
    }

    /// Trees made by chance: nothing is missing, no two lines share a lane
    /// at the same row, and every line ends in a dot.
    #[test]
    fn any_tree_gives_a_sound_graph() {
        let mut x: u64 = 88_172_645_463_325_252;
        let mut chance = |n: u64| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x % n
        };
        for _ in 0..200 {
            let n = 2 + chance(60);
            let mut list = vec![version(1, None, 0, Did::Start)];
            for id in 2..=n {
                let from = if chance(3) > 0 { id - 1 } else { 1 + chance(id - 1) };
                // (Some lost their beginning.)
                let from = (chance(25) > 0).then_some(from);
                list.push(version(id, from, id * 50, if chance(2) == 0 { Did::Moved } else { Did::Typed }));
            }
            let h = History::from_file(list, Some(1 + chance(n)), n);
            let mut open = HashSet::new();
            let (rows, lanes, used) = graph(&h, &open);
            assert!(used <= LANES && rows.len() == lanes.len());
            for (i, l) in lanes.iter().enumerate() {
                let next = lanes.get(i + 1).copied().unwrap_or_default();
                assert_eq!(l.down, next.up | next.joins, "what goes down arrives below");
                assert_eq!(next.up & next.joins, 0);
                if let Some(d) = l.dot {
                    assert_eq!(l.joins & (1 << d), 0);
                } else {
                    assert_eq!((l.up, l.joins), (l.down, 0), "lines only pass");
                }
            }
            // Everything unfolded: every version once.
            for id in 0..=n {
                open.extend([Fold::Same(id), Fold::Lines(id), Fold::Line(id)]);
            }
            for rows in [graph(&h, &open).0, super::rows(&h, Filter::All, &open)] {
                let mut all: Vec<u64> = ids(&rows).iter().map(|r| r.0).collect();
                all.sort();
                assert_eq!(all, (1..=n).collect::<Vec<_>>());
            }
        }
    }

    #[test]
    fn dates_are_right() {
        assert_eq!(utc(0), Local { year: 1970, month: 1, day: 1, hour: 0, minute: 0 });
        assert_eq!(utc(951_827_696), Local { year: 2000, month: 2, day: 29, hour: 12, minute: 34 });
        assert_eq!(utc(1_798_545_321).date(), (2026, 12, 29));
        assert_eq!(utc(1_798_761_600).date(), (2027, 1, 1));
    }
}
