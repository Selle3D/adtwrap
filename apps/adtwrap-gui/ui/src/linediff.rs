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

/// The runs of `new` that differ from `old`, in order. `None` when the changed middle is
/// too large to compare line by line.
pub fn diff(old: &str, new: &str) -> Option<Vec<Hunk>> {
    let a: Vec<&str> = old.lines().collect();
    let b: Vec<&str> = new.lines().collect();
    let prefix = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let suffix = a[prefix..]
        .iter()
        .rev()
        .zip(b[prefix..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let a = &a[prefix..a.len() - suffix];
    let b = &b[prefix..b.len() - suffix];
    let (n, m) = (a.len(), b.len());
    if n == 0 && m == 0 {
        return Some(Vec::new());
    }
    if n.saturating_mul(m) > MAX_CELLS {
        return None;
    }

    // lcs[i][j]: length of the longest common subsequence of a[i..] and b[j..]. The cap
    // keeps min(n, m) under 2000, so u16 is enough.
    let w = m + 1;
    let mut lcs = vec![0u16; (n + 1) * w];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i * w + j] = if a[i] == b[j] {
                lcs[(i + 1) * w + j + 1] + 1
            } else {
                lcs[(i + 1) * w + j].max(lcs[i * w + j + 1])
            };
        }
    }

    let mut hunks = Vec::new();
    // The run being built: first new index, and whether any new line is in it.
    let mut open: Option<(usize, bool)> = None;
    let (mut i, mut j) = (0, 0);
    let close = |open: &mut Option<(usize, bool)>, j: usize, hunks: &mut Vec<Hunk>| {
        if let Some((start, inserted)) = open.take() {
            hunks.push(if inserted {
                Hunk {
                    new_start: prefix + start + 1,
                    new_end: prefix + j,
                    deleted_only: false,
                }
            } else {
                Hunk {
                    new_start: prefix + j + 1,
                    new_end: prefix + j + 1,
                    deleted_only: true,
                }
            });
        }
    };
    while i < n || j < m {
        if i < n && j < m && a[i] == b[j] {
            close(&mut open, j, &mut hunks);
            i += 1;
            j += 1;
        } else if j == m || (i < n && lcs[(i + 1) * w + j] >= lcs[i * w + j + 1]) {
            // a[i] was removed.
            open.get_or_insert((j, false));
            i += 1;
        } else {
            // b[j] was added.
            open.get_or_insert((j, false)).1 = true;
            j += 1;
        }
    }
    close(&mut open, j, &mut hunks);
    Some(hunks)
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
}
