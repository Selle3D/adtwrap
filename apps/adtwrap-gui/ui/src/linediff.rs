//! Which lines of a text changed: the preview diffs the script it shows against the one
//! that replaces it, to mark what an edit or an import did. No dependencies.
//!
//! Line numbers are 1-based, like the `L{n}` ids of the script pane, and always count
//! lines of the new text (split with [`str::lines`]).

/// One run of changed lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hunk {
    /// First new line of the run.
    pub new_start: usize,
    /// Last new line of the run, inclusive.
    pub new_end: usize,
    /// Lines were only removed here. `new_start == new_end` is then the line that now
    /// follows the removed ones; one past the last line when they were at the end.
    pub deleted_only: bool,
}

impl Hunk {
    /// How many new lines the run covers (0 for a removal).
    pub fn new_lines(&self) -> usize {
        if self.deleted_only {
            0
        } else {
            self.new_end + 1 - self.new_start
        }
    }
}

/// The largest LCS table (old lines x new lines, after the common start and end are cut)
/// worth building. Past it the change is far too big to mark anyway.
const MAX_CELLS: usize = 2_000_000;

/// One line of a comparison, as indexes (0-based) into the old and new lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    /// The same in both.
    Same(usize, usize),
    /// An old line that is gone.
    Del(usize),
    /// A new line.
    Add(usize),
}

/// How `old` becomes `new`, line by line ([`str::lines`]): every line of both, in order,
/// removals before the additions that replace them. `None` when the changed middle is
/// too large to compare line by line.
pub fn ops(old: &str, new: &str) -> Option<Vec<Op>> {
    let a: Vec<&str> = old.lines().collect();
    let b: Vec<&str> = new.lines().collect();
    let prefix = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let suffix = a[prefix..]
        .iter()
        .rev()
        .zip(b[prefix..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let mid_a = &a[prefix..a.len() - suffix];
    let mid_b = &b[prefix..b.len() - suffix];
    let (n, m) = (mid_a.len(), mid_b.len());
    if n.saturating_mul(m) > MAX_CELLS {
        return None;
    }
    let mut out: Vec<Op> = (0..prefix).map(|k| Op::Same(k, k)).collect();
    out.reserve(n + m + suffix);

    // lcs[i][j]: length of the longest common subsequence of a[i..] and b[j..]. The cap
    // keeps min(n, m) under 2000, so u16 is enough.
    let w = m + 1;
    let mut lcs = vec![0u16; (n + 1) * w];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i * w + j] = if mid_a[i] == mid_b[j] {
                lcs[(i + 1) * w + j + 1] + 1
            } else {
                lcs[(i + 1) * w + j].max(lcs[i * w + j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    while i < n || j < m {
        if i < n && j < m && mid_a[i] == mid_b[j] {
            out.push(Op::Same(prefix + i, prefix + j));
            i += 1;
            j += 1;
        } else if j == m || (i < n && lcs[(i + 1) * w + j] >= lcs[i * w + j + 1]) {
            out.push(Op::Del(prefix + i));
            i += 1;
        } else {
            out.push(Op::Add(prefix + j));
            j += 1;
        }
    }
    out.extend((0..suffix).map(|k| Op::Same(prefix + n + k, prefix + m + k)));
    Some(out)
}

/// The runs of `new` that differ from `old`, in order. `None` when the changed middle is
/// too large to compare line by line.
pub fn diff(old: &str, new: &str) -> Option<Vec<Hunk>> {
    let mut hunks = Vec::new();
    // The run being built: first new index, and whether any new line is in it.
    let mut open: Option<(usize, bool)> = None;
    // New lines passed so far.
    let mut j = 0;
    let close = |open: &mut Option<(usize, bool)>, j: usize, hunks: &mut Vec<Hunk>| {
        if let Some((start, inserted)) = open.take() {
            hunks.push(if inserted {
                Hunk {
                    new_start: start + 1,
                    new_end: j,
                    deleted_only: false,
                }
            } else {
                Hunk {
                    new_start: j + 1,
                    new_end: j + 1,
                    deleted_only: true,
                }
            });
        }
    };
    for op in ops(old, new)? {
        match op {
            Op::Same(..) => {
                close(&mut open, j, &mut hunks);
                j += 1;
            }
            Op::Del(_) => {
                open.get_or_insert((j, false));
            }
            Op::Add(_) => {
                open.get_or_insert((j, false)).1 = true;
                j += 1;
            }
        }
    }
    close(&mut open, j, &mut hunks);
    Some(hunks)
}

/// The changes of `ops` with `context` unchanged lines around each, as runs to show one
/// after the other; changes closer than twice the context share a run. Empty when
/// nothing changed.
pub fn unified(ops: &[Op], context: usize) -> Vec<&[Op]> {
    let mut out: Vec<&[Op]> = Vec::new();
    let mut run: Option<(usize, usize)> = None;
    for (k, op) in ops.iter().enumerate() {
        if matches!(op, Op::Same(..)) {
            continue;
        }
        let (from, to) = (k.saturating_sub(context), (k + context + 1).min(ops.len()));
        run = match run {
            Some((s, e)) if from <= e => Some((s, to)),
            Some((s, e)) => {
                out.push(&ops[s..e]);
                Some((from, to))
            }
            None => Some((from, to)),
        };
    }
    if let Some((s, e)) = run {
        out.push(&ops[s..e]);
    }
    out
}

/// Whether a field span keyed `span` belongs to the edited field `edited`: the same key,
/// or a part of it. `install[1]` covers `install[1].params.Path`, not `install[10]`.
pub fn covers(edited: &str, span: &str) -> bool {
    span.strip_prefix(edited)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(['.', '[']))
}

/// What to mark after an edit of the fields `edited`, given the script's field spans
/// `(key, start, end)` and the diff against the previous script (`None` when it was too
/// large to compute).
///
/// - No span belongs to an edited field (a parameter just removed, say): `None`, mark
///   the diff as it is.
/// - The edit changed nothing: nothing.
/// - The diff touches those spans: the changed lines inside them, and the removals at or
///   right after them. Other changes are left out.
/// - Otherwise the spans of the last edited field that has any, whole: the diff is too
///   large, or it lies elsewhere. A step moved to another phase is the usual case: the
///   diff keeps the long step in place and moves the headers and steps around it. Such
///   a move (only `.phase` keys) always marks the step's spans, never the diff's guess.
pub fn by_field(
    edited: &[String],
    spans: &[(&str, usize, usize)],
    diff: Option<&[Hunk]>,
) -> Option<Vec<Hunk>> {
    let of = |key: &String| -> Vec<(usize, usize)> {
        spans
            .iter()
            .filter(|(k, _, _)| covers(key, k))
            .map(|&(_, s, e)| (s, e))
            .collect()
    };
    let matching: Vec<(usize, usize)> = edited.iter().flat_map(of).collect();
    if matching.is_empty() {
        return None;
    }
    if diff.is_some_and(<[Hunk]>::is_empty) {
        return Some(Vec::new());
    }
    let moved = edited.iter().all(|k| k.ends_with(".phase"));
    if let (Some(diff), false) = (diff, moved) {
        let touched = clip(diff, &matching);
        if !touched.is_empty() {
            return Some(merge(touched));
        }
    }
    let best = edited.iter().rev().map(of).find(|s| !s.is_empty())?;
    Some(merge(
        best.into_iter()
            .map(|(s, e)| Hunk {
                new_start: s,
                new_end: e,
                deleted_only: false,
            })
            .collect(),
    ))
}

/// The parts of `diff` inside `spans`, and its removals at or right after one.
fn clip(diff: &[Hunk], spans: &[(usize, usize)]) -> Vec<Hunk> {
    let mut out = Vec::new();
    for h in diff {
        for &(s, e) in spans {
            if h.deleted_only {
                if (s..=e + 1).contains(&h.new_start) {
                    out.push(*h);
                }
            } else {
                let (from, to) = (h.new_start.max(s), h.new_end.min(e));
                if from <= to {
                    out.push(Hunk {
                        new_start: from,
                        new_end: to,
                        deleted_only: false,
                    });
                }
            }
        }
    }
    out
}

/// In order, with overlapping or touching runs joined and repeated removals dropped.
fn merge(mut hunks: Vec<Hunk>) -> Vec<Hunk> {
    hunks.sort_by_key(|h| (h.new_start, h.deleted_only, h.new_end));
    let mut out: Vec<Hunk> = Vec::new();
    for h in hunks {
        match out.last_mut() {
            Some(last) if h.deleted_only && last.deleted_only && last.new_start == h.new_start => {}
            Some(last)
                if !h.deleted_only && !last.deleted_only && h.new_start <= last.new_end + 1 =>
            {
                last.new_end = last.new_end.max(h.new_end);
            }
            _ => out.push(h),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(lines: &[&str]) -> String {
        lines.join("\n")
    }

    fn changed(start: usize, end: usize) -> Hunk {
        Hunk {
            new_start: start,
            new_end: end,
            deleted_only: false,
        }
    }

    #[test]
    fn identical() {
        let t = text(&["a", "b", "c"]);
        assert_eq!(diff(&t, &t), Some(vec![]));
        assert_eq!(diff("", ""), Some(vec![]));
    }

    #[test]
    fn one_change() {
        let old = text(&["a", "b", "c", "d"]);
        let new = text(&["a", "B", "c", "d"]);
        assert_eq!(diff(&old, &new), Some(vec![changed(2, 2)]));
    }

    #[test]
    fn one_insert() {
        let old = text(&["a", "b", "c"]);
        let new = text(&["a", "b", "x", "y", "c"]);
        assert_eq!(diff(&old, &new), Some(vec![changed(3, 4)]));
        // At the very end, too.
        let new = text(&["a", "b", "c", "z"]);
        assert_eq!(diff(&old, &new), Some(vec![changed(4, 4)]));
    }

    #[test]
    fn one_deletion() {
        let old = text(&["a", "b", "c", "d"]);
        let new = text(&["a", "d"]);
        let gone = Hunk {
            new_start: 2,
            new_end: 2,
            deleted_only: true,
        };
        assert_eq!(diff(&old, &new), Some(vec![gone]));
        assert_eq!(gone.new_lines(), 0);
        // The last line: the marker points one past the end.
        let new = text(&["a", "b", "c"]);
        let end = Hunk {
            new_start: 4,
            new_end: 4,
            deleted_only: true,
        };
        assert_eq!(diff(&old, &new), Some(vec![end]));
    }

    #[test]
    fn two_hunks_far_apart() {
        let old: Vec<String> = (0..500).map(|n| format!("line {n}")).collect();
        let mut new = old.clone();
        new[10] = "changed near the top".into();
        new[480] = "changed near the end".into();
        new.insert(481, "and one added".into());
        let old = old.join("\n");
        let new = new.join("\n");
        assert_eq!(
            diff(&old, &new),
            Some(vec![changed(11, 11), changed(481, 482)])
        );
    }

    #[test]
    fn replaced_and_removed_lines_make_one_run() {
        let old = text(&["a", "b", "c", "d", "e"]);
        let new = text(&["a", "X", "e"]);
        assert_eq!(diff(&old, &new), Some(vec![changed(2, 2)]));
    }

    #[test]
    fn too_large_a_middle_is_not_compared() {
        let old: String = (0..3000).map(|n| format!("old {n}\n")).collect();
        let new: String = (0..3000).map(|n| format!("new {n}\n")).collect();
        assert_eq!(diff(&old, &new), None);
    }

    #[test]
    fn ops_list_every_line() {
        let old = text(&["a", "b", "c", "d"]);
        let new = text(&["a", "B", "c", "d", "e"]);
        assert_eq!(
            ops(&old, &new),
            Some(vec![
                Op::Same(0, 0),
                Op::Del(1),
                Op::Add(1),
                Op::Same(2, 2),
                Op::Same(3, 3),
                Op::Add(4),
            ])
        );
        assert_eq!(ops("", ""), Some(vec![]));
        assert_eq!(ops("", "x"), Some(vec![Op::Add(0)]));
        assert_eq!(ops("x", ""), Some(vec![Op::Del(0)]));
    }

    #[test]
    fn unified_runs_keep_their_context() {
        let old: Vec<String> = (0..20).map(|n| format!("line {n}")).collect();
        let mut new = old.clone();
        new[2] = "two".into();
        new[4] = "four".into();
        new[15] = "fifteen".into();
        let ops = ops(&old.join("\n"), &new.join("\n")).unwrap();
        let runs = unified(&ops, 2);
        // Lines 2 and 4 are close and share a run, 15 has its own.
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].first(), Some(&Op::Same(0, 0)));
        assert_eq!(runs[0].last(), Some(&Op::Same(6, 6)));
        assert_eq!(runs[1].first(), Some(&Op::Same(13, 13)));
        assert_eq!(runs[1].last(), Some(&Op::Same(17, 17)));
        let same: Vec<Op> = (0..3).map(|k| Op::Same(k, k)).collect();
        assert!(unified(&same, 3).is_empty());
    }

    #[test]
    fn a_key_covers_its_parts_only() {
        assert!(covers("install[1]", "install[1]"));
        assert!(covers("install[1]", "install[1].params.Path"));
        assert!(covers(
            "behaviour.processes_to_close",
            "behaviour.processes_to_close[0]"
        ));
        assert!(!covers("install[1]", "install[10]"));
        assert!(!covers("install[1].params.Path", "install[1]"));
        assert!(!covers("app.name", "app.names"));
    }

    fn keys(k: &[&str]) -> Vec<String> {
        k.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn without_a_span_the_diff_decides() {
        let spans = [("app.vendor", 5, 5)];
        let diff = [changed(9, 9)];
        assert_eq!(
            by_field(&keys(&["portal.notes"]), &spans, Some(&diff)),
            None
        );
        assert_eq!(by_field(&[], &spans, Some(&diff)), None);
    }

    #[test]
    fn the_span_keeps_only_its_changed_lines() {
        // The field is lines 10-14; the diff also caught line 3 and ran over the end.
        let spans = [("install[0].condition", 10, 14), ("app.vendor", 3, 3)];
        let diff = [changed(3, 3), changed(10, 10), changed(14, 16)];
        assert_eq!(
            by_field(&keys(&["install[0].condition"]), &spans, Some(&diff)),
            Some(vec![changed(10, 10), changed(14, 14)])
        );
        // The parent key takes every span under it.
        let spans = [
            ("upgrade[1].name", 20, 21),
            ("upgrade[1].name_match", 21, 21),
        ];
        let diff = [changed(20, 21)];
        assert_eq!(
            by_field(&keys(&["upgrade[1]"]), &spans, Some(&diff)),
            Some(vec![changed(20, 21)])
        );
    }

    #[test]
    fn several_spans_of_one_key_are_all_marked() {
        let spans = [
            ("behaviour.show_progress", 40, 41),
            ("behaviour.show_progress", 90, 91),
            ("behaviour.show_progress", 140, 141),
        ];
        let diff = [changed(39, 40), changed(90, 91), changed(140, 141)];
        assert_eq!(
            by_field(&keys(&["behaviour.show_progress"]), &spans, Some(&diff)),
            Some(vec![changed(40, 40), changed(90, 91), changed(140, 141)])
        );
    }

    #[test]
    fn a_removal_next_to_the_span_is_kept() {
        let gone = Hunk {
            new_start: 13,
            new_end: 13,
            deleted_only: true,
        };
        let far = Hunk {
            new_start: 50,
            new_end: 50,
            deleted_only: true,
        };
        let spans = [("install[0].condition", 10, 12)];
        assert_eq!(
            by_field(&keys(&["install[0].condition"]), &spans, Some(&[gone, far])),
            Some(vec![gone])
        );
    }

    #[test]
    fn changes_elsewhere_or_none_at_all() {
        let spans = [("app.vendor", 5, 5)];
        // The edit changed nothing in the script: nothing to mark.
        assert_eq!(
            by_field(&keys(&["app.vendor"]), &spans, Some(&[])),
            Some(vec![])
        );
        // It changed something, but not in its span: the span is what the edit wrote.
        assert_eq!(
            by_field(&keys(&["app.vendor"]), &spans, Some(&[changed(9, 9)])),
            Some(vec![changed(5, 5)])
        );
    }

    #[test]
    fn a_step_moved_to_another_phase_is_marked_where_it_landed() {
        // Lines 30-60 are the step in its new phase. The diff kept it in place and
        // reported the headers it passed, plus one blank line of the step.
        let spans = [("install[1]", 30, 60), ("install[1].phase", 30, 60)];
        let diff = [changed(10, 14), changed(30, 30)];
        assert_eq!(
            by_field(&keys(&["install[1].phase"]), &spans, Some(&diff)),
            Some(vec![changed(30, 60)])
        );
    }

    #[test]
    fn a_removed_parameter_falls_back_to_the_diff() {
        // The invocation line is still there, but nothing names FilePath any more.
        let spans = [
            ("install[1].command", 41, 41),
            ("install[1].params.Action", 41, 41),
        ];
        let diff = [changed(41, 41)];
        assert_eq!(
            by_field(&keys(&["install[1].params.FilePath"]), &spans, Some(&diff)),
            None
        );
    }

    #[test]
    fn without_a_diff_the_last_field_with_spans_is_marked() {
        let spans = [
            ("app.vendor", 5, 5),
            ("app.name", 6, 6),
            ("app.name", 30, 31),
        ];
        assert_eq!(
            by_field(
                &keys(&["app.vendor", "app.name", "portal.notes"]),
                &spans,
                None
            ),
            Some(vec![changed(6, 6), changed(30, 31)])
        );
    }
}
