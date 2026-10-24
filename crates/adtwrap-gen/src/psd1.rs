//! Line-based edits of PowerShell data files (`config.psd1`, `strings.psd1`).
//!
//! The files are hashtables of hashtables with one key per line. An edit replaces the
//! value on one line and leaves every comment, blank line and the signature-free layout
//! as PSAppDeployToolkit wrote it.

use adtwrap_types::ParamValue;

use crate::ps::quote;

pub fn literal(value: &ParamValue) -> String {
    match value {
        ParamValue::Bool(true) => "$true".into(),
        ParamValue::Bool(false) => "$false".into(),
        ParamValue::Int(i) => i.to_string(),
        ParamValue::Float(f) => f.to_string(),
        // An empty string means "not set" in a config file.
        ParamValue::String(s) if s.is_empty() => "$null".into(),
        ParamValue::String(s) => quote(s),
        ParamValue::Array(items) => format!(
            "@({})",
            items.iter().map(literal).collect::<Vec<_>>().join(", ")
        ),
    }
}

/// Sets `key` inside the top-level section `section` (`Toolkit`, `MSI`, ...). Returns
/// `false` when the section or key does not exist, so the caller can report it.
pub fn set(text: &mut String, section: &str, key: &str, value: &str) -> bool {
    let Some(at) = find(text, section, key) else {
        return false;
    };
    let mut out = String::with_capacity(text.len() + value.len());
    for (n, line) in text.split_inclusive('\n').enumerate() {
        if n == at {
            let indent = line.len() - line.trim_start().len();
            let eol = if line.ends_with("\r\n") {
                "\r\n"
            } else if line.ends_with('\n') {
                "\n"
            } else {
                ""
            };
            out.push_str(&format!("{}{key} = {value}{eol}", &line[..indent]));
        } else {
            out.push_str(line);
        }
    }
    *text = out;
    true
}

/// The line [`set`] writes `key` of `section` on: 0-based, counting lines ended by `\n`.
/// `None` when the section or key does not exist.
pub fn find(text: &str, section: &str, key: &str) -> Option<usize> {
    let mut depth_in_section: Option<i32> = None;
    for (n, line) in text.split_inclusive('\n').enumerate() {
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        match depth_in_section {
            None => {
                if indent == 4 && is_assignment_of(trimmed, section) && trimmed.contains("@{") {
                    depth_in_section = Some(1);
                }
            }
            Some(depth) => {
                // Only direct children of the section (depth 1) are candidates.
                if depth == 1 && is_assignment_of(trimmed, key) && !trimmed.contains("@{") {
                    return Some(n);
                }
                let opens = trimmed.matches("@{").count() as i32;
                let closes = if trimmed.starts_with('}') { 1 } else { 0 };
                let d = depth + opens - closes;
                // At 0 the section is left.
                depth_in_section = (d > 0).then_some(d);
            }
        }
    }
    None
}

/// One key of a top-level section, as the file has it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Key {
    pub section: String,
    pub key: String,
    /// As written after `=`.
    pub value: String,
    /// The `#` lines just above it, without the `#`.
    pub comment: String,
}

/// The keys [`set`] can write: the direct children of each top-level section that are
/// not hashtables themselves, in file order.
pub fn keys(text: &str) -> Vec<Key> {
    let mut out = Vec::new();
    let mut section: Option<(String, i32)> = None;
    let mut comment: Vec<String> = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        match &mut section {
            None => {
                if indent == 4
                    && trimmed.contains("@{")
                    && let Some((name, _)) = trimmed.split_once('=')
                {
                    section = Some((name.trim().to_string(), 1));
                    comment.clear();
                }
            }
            Some((name, depth)) => {
                if let Some(c) = trimmed.strip_prefix('#') {
                    comment.push(c.trim().to_string());
                    continue;
                }
                if *depth == 1
                    && !trimmed.contains("@{")
                    && let Some((key, value)) = trimmed.split_once('=')
                    && !key.trim().is_empty()
                    && key
                        .trim()
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_')
                {
                    out.push(Key {
                        section: name.clone(),
                        key: key.trim().to_string(),
                        value: value.trim().to_string(),
                        comment: comment.join(" "),
                    });
                }
                if !trimmed.is_empty() {
                    comment.clear();
                }
                let opens = trimmed.matches("@{").count() as i32;
                let closes = if trimmed.starts_with('}') { 1 } else { 0 };
                *depth += opens - closes;
                if *depth <= 0 {
                    section = None;
                }
            }
        }
    }
    out
}

fn is_assignment_of(trimmed: &str, key: &str) -> bool {
    trimmed
        .strip_prefix(key)
        .is_some_and(|rest| rest.trim_start().starts_with('='))
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONFIG: &str = "@{\r\n    Assets = @{\r\n        Logo = '..\\Assets\\AppIcon.png'\r\n    }\r\n    Toolkit = @{\r\n        # The name shown in dialogs.\r\n        CompanyName = 'PSAppDeployToolkit'\r\n        LogPath = '$envWinDir\\Logs\\Software'\r\n    }\r\n    UI = @{\r\n        FluentAccentColor = $null\r\n    }\r\n}\r\n";

    #[test]
    fn sets_a_key_in_its_section_only() {
        let mut t = CONFIG.to_string();
        assert!(set(
            &mut t,
            "Toolkit",
            "CompanyName",
            &literal(&"Contoso IT".into())
        ));
        assert!(t.contains(
            "        # The name shown in dialogs.\r\n        CompanyName = 'Contoso IT'\r\n"
        ));
        assert!(set(
            &mut t,
            "UI",
            "FluentAccentColor",
            &literal(&ParamValue::Int(0x0B5CAD))
        ));
        assert!(t.contains("FluentAccentColor = 744621\r\n"));
        assert!(
            !set(&mut t, "UI", "CompanyName", "'x'"),
            "keys are looked up in the named section"
        );
        assert!(!set(&mut t, "Nope", "Logo", "'x'"));
        assert!(t.ends_with("}\r\n"));
    }

    #[test]
    fn keys_lists_what_set_can_write() {
        let src = "@{\r\n    Assets = @{\r\n        # Specify filename of the logo.\r\n        Logo = '..\\Assets\\AppIcon.png'\r\n    }\r\n\r\n    UI = @{\r\n        # One.\r\n        # Two.\r\n        DefaultTimeout = 3300\r\n\r\n        Nested = @{\r\n            Inner = 1\r\n        }\r\n        FluentAccentColor = $null\r\n    }\r\n}\r\n";
        let k = keys(src);
        let names: Vec<(&str, &str, &str, &str)> = k
            .iter()
            .map(|k| {
                (
                    k.section.as_str(),
                    k.key.as_str(),
                    k.value.as_str(),
                    k.comment.as_str(),
                )
            })
            .collect();
        assert_eq!(
            names,
            [
                (
                    "Assets",
                    "Logo",
                    "'..\\Assets\\AppIcon.png'",
                    "Specify filename of the logo."
                ),
                ("UI", "DefaultTimeout", "3300", "One. Two."),
                ("UI", "FluentAccentColor", "$null", ""),
            ]
        );
        for k in &k {
            assert!(find(src, &k.section, &k.key).is_some(), "{k:?}");
        }
    }

    #[test]
    fn nested_keys_are_not_matched_at_section_level() {
        let src = "@{\n    CloseAppsPrompt = @{\n        Fluent = @{\n            CustomMessage = 'inner'\n        }\n        CustomMessage = ''\n    }\n}\n";
        let mut t = src.to_string();
        assert!(set(
            &mut t,
            "CloseAppsPrompt",
            "CustomMessage",
            "'Save your work'"
        ));
        assert!(
            t.contains("CustomMessage = 'inner'")
                && t.contains("        CustomMessage = 'Save your work'\n")
        );
        assert_eq!(find(&t, "CloseAppsPrompt", "CustomMessage"), Some(5));
    }

    #[test]
    fn find_names_the_line_set_writes() {
        let mut t = CONFIG.to_string();
        assert_eq!(find(&t, "Toolkit", "LogPath"), Some(7));
        assert_eq!(find(&t, "Assets", "Logo"), Some(2));
        assert_eq!(find(&t, "UI", "LogPath"), None);
        // A value over two lines starts on the same line.
        assert!(set(&mut t, "Toolkit", "CompanyName", "'Contoso\r\nIT'"));
        assert_eq!(t.lines().nth(6), Some("        CompanyName = 'Contoso"));
        assert_eq!(find(&t, "Toolkit", "CompanyName"), Some(6));
        assert_eq!(find(&t, "Toolkit", "LogPath"), Some(8));
    }
}
