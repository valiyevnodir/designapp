//! The version history as a list (no drawing): the line the document is on,
//! newest first; where other lines start, one row that unfolds into them.
//! So any number of lines fits: the list only gets longer, never wider.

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
            // Steps like it right before it.
            let mut first = i;
            if !self.alone(id) {
                let v = &self.versions[&id];
                while first > 0 {
                    let (b, last) = (&self.versions[&line[first - 1]], &self.versions[&line[first]]);
                    let same = b.what.did == v.what.did && b.what.kind == v.what.kind && b.canvas.as_ref().map(|c| c.0) == v.canvas.as_ref().map(|c| c.0);
                    if !same || self.alone(b.id) || last.time.saturating_sub(b.time) > TOGETHER {
                        break;
                    }
                    first -= 1;
                }
            }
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

/// The list's rows, top to bottom. With a filter: every version it lets
/// through, of all lines, newest first.
pub fn rows(history: &History, filter: Filter, open: &HashSet<Fold>) -> Vec<Row> {
    let versions = history.versions();
    let mut out = Vec::new();
    if filter == Filter::All {
        let mut after: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
        for v in versions.values() {
            if let Some(from) = v.from {
                after.entry(from).or_default().push(v.id);
            }
        }
        let tree = Tree { versions, after, history, open };
        let mut line = vec![history.here()];
        while let Some(before) = versions.get(&line[line.len() - 1]).and_then(|v| v.from).filter(|f| versions.contains_key(f)) {
            line.push(before);
        }
        let root = line[line.len() - 1];
        line.reverse();
        let mut on = tree.line(history.here());
        line.pop();
        line.append(&mut on);
        tree.rows(&line, 0, &mut out);
        // Lines whose beginning was cleared or thinned away.
        let mut roots: Vec<u64> = versions.values().filter(|v| v.id != root && v.from.is_none_or(|f| !versions.contains_key(&f))).map(|v| v.id).collect();
        roots.sort();
        for start in roots.into_iter().rev() {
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
    // A line for each day, among the rows of the outermost line.
    let (mut with_days, mut day) = (Vec::with_capacity(out.len() + 8), None);
    for (i, row) in out.iter().enumerate() {
        if let Row::Version { depth: 0, .. } | Row::Lines { depth: 0, .. } = row {
            // (The row for other lines belongs to the version below them.)
            let id = out[i..].iter().find_map(|r| match r {
                Row::Version { id, depth: 0, .. } => Some(*id),
                _ => None,
            });
            if let Some(v) = id.and_then(|id| versions.get(&id)) {
                let date = local(v.time).date();
                if day != Some(date) {
                    day = Some(date);
                    with_days.push(Row::Day(v.time));
                }
            }
        }
        with_days.push(*row);
    }
    with_days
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

    #[test]
    fn dates_are_right() {
        assert_eq!(utc(0), Local { year: 1970, month: 1, day: 1, hour: 0, minute: 0 });
        assert_eq!(utc(951_827_696), Local { year: 2000, month: 2, day: 29, hour: 12, minute: 34 });
        assert_eq!(utc(1_798_545_321).date(), (2026, 12, 29));
        assert_eq!(utc(1_798_761_600).date(), (2027, 1, 1));
    }
}
