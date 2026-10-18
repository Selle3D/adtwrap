//! Text that says which field wrote each line: the script, the detection scripts and the
//! data files the preview shows. Line numbers are 1-based and count `\n`, like
//! [`str::lines`] does.

use std::collections::HashMap;

use crate::script::FieldSpan;

/// A rendered file and the lines each field wrote.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tagged {
    pub text: String,
    pub fields: Vec<FieldSpan>,
}

/// Field spans, one per run of adjacent lines with the same key.
#[derive(Debug, Default)]
pub(crate) struct Spans {
    out: Vec<FieldSpan>,
    last: HashMap<String, usize>,
}

impl Spans {
    /// Lines `start..=end` were written from `key`; joined to the key's last span when
    /// they touch it.
    pub(crate) fn add(&mut self, key: &str, start: usize, end: usize) {
        match self.last.get(key) {
            Some(&i) if self.out[i].end + 1 >= start => {
                self.out[i].end = self.out[i].end.max(end);
            }
            _ => {
                self.last.insert(key.to_string(), self.out.len());
                self.out.push(FieldSpan {
                    key: key.to_string(),
                    start,
                    end,
                });
            }
        }
    }

    pub(crate) fn into_vec(self) -> Vec<FieldSpan> {
        self.out
    }
}

/// Builds a [`Tagged`] text piece by piece.
#[derive(Debug)]
pub(crate) struct Builder {
    text: String,
    spans: Spans,
    /// The line the next piece starts on.
    line: usize,
}

impl Builder {
    pub(crate) fn new() -> Self {
        Self {
            text: String::new(),
            spans: Spans::default(),
            line: 1,
        }
    }

    /// Text no field wrote.
    pub(crate) fn push(&mut self, s: &str) {
        self.push_keys(s, &[] as &[&str]);
    }

    /// Text written from `keys`. A piece that does not end a line shares its last line
    /// with the next piece.
    pub(crate) fn push_keys<S: AsRef<str>>(&mut self, s: &str, keys: &[S]) {
        if s.is_empty() {
            return;
        }
        let breaks = s.matches('\n').count();
        let start = self.line;
        let end = if s.ends_with('\n') {
            start + breaks - 1
        } else {
            start + breaks
        };
        for key in keys {
            self.spans.add(key.as_ref(), start, end);
        }
        self.text.push_str(s);
        self.line += breaks;
    }

    pub(crate) fn finish(self) -> Tagged {
        Tagged {
            text: self.text,
            fields: self.spans.into_vec(),
        }
    }
}

/// The new lines that differ from `old`, 1-based. Lines only removed are left out: there
/// is no new line to mark.
#[cfg(test)]
pub(crate) fn changed_lines(old: &str, new: &str) -> Vec<usize> {
    let a: Vec<&str> = old.lines().collect();
    let b: Vec<&str> = new.lines().collect();
    let pre = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let suf = a[pre..]
        .iter()
        .rev()
        .zip(b[pre..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let (a, b) = (&a[pre..a.len() - suf], &b[pre..b.len() - suf]);
    let (n, m) = (a.len(), b.len());
    let mut lcs = vec![vec![0usize; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i][j] = if a[i] == b[j] {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }
    let (mut i, mut j, mut out) = (0, 0, Vec::new());
    while j < m {
        if i < n && a[i] == b[j] {
            i += 1;
            j += 1;
        } else if i < n && lcs[i + 1][j] >= lcs[i][j + 1] {
            i += 1;
        } else {
            out.push(pre + j + 1);
            j += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pieces_count_their_lines() {
        let mut b = Builder::new();
        b.push("a\r\n");
        b.push_keys("b\r\nc\r\n", &["x"]);
        b.push_keys("d", &["y"]);
        b.push_keys("\r\ne\r\n", &["z"]);
        b.push_keys("f\r\n", &["x"]);
        let t = b.finish();
        assert_eq!(t.text, "a\r\nb\r\nc\r\nd\r\ne\r\nf\r\n");
        let span = |key: &str, start, end| FieldSpan {
            key: key.into(),
            start,
            end,
        };
        assert_eq!(
            t.fields,
            vec![
                span("x", 2, 3),
                span("y", 4, 4),
                span("z", 4, 5),
                span("x", 6, 6)
            ]
        );
    }
}
