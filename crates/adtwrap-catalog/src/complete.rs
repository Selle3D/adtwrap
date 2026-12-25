//! Catalog-driven IntelliSense: what to offer at a cursor position in PowerShell text.
//!
//! This is deliberately a small, line-oriented model rather than a PowerShell parser.
//! It understands the cases a deployment script needs: a command name being typed, a
//! `-Parameter` after a known command, a value for a `ValidateSet` parameter, a file name
//! for a path-like parameter, and `$adtSession.` members.

use adtwrap_types::Catalog;
use serde::Serialize;

use crate::CatalogExt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CompletionKind {
    Command,
    Parameter,
    Value,
    File,
    Variable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Completion {
    pub kind: CompletionKind,
    pub label: String,
    /// Text that replaces the word under the cursor.
    pub insert: String,
    pub detail: Option<String>,
}

/// Members of the session object a deployment script reads most.
const SESSION_MEMBERS: &[(&str, &str)] = &[
    ("AppVendor", "Publisher"),
    ("AppName", "Application name"),
    ("AppVersion", "Application version"),
    ("AppArch", "Architecture"),
    ("AppLang", "Language"),
    ("AppRevision", "Packaging revision"),
    ("DeploymentType", "Install, Uninstall or Repair"),
    ("DeployMode", "Auto, Interactive, NonInteractive or Silent"),
    ("DirFiles", "The package's Files folder"),
    ("DirSupportFiles", "The package's SupportFiles folder"),
    ("InstallPhase", "The current phase"),
    ("LogPath", "Folder the toolkit logs to"),
    ("UseDefaultMsi", "Zero-config MSI in use"),
];

/// Completions for `line` with the cursor at byte `col`. `files` are names under the
/// project's `Files` and `SupportFiles` folders.
pub fn complete(catalog: &Catalog, line: &str, col: usize, files: &[String]) -> Vec<Completion> {
    // A cursor inside a letter counts as before it.
    let end = (0..=col.min(line.len()))
        .rev()
        .find(|i| line.is_char_boundary(*i))
        .unwrap_or(0);
    let before = &line[..end];
    let word_start = before
        .rfind(|c: char| c.is_whitespace() || matches!(c, '(' | '{' | ';' | '|' | '\'' | '"' | '='))
        .map_or(0, |i| i + 1);
    let word = &before[word_start..];

    if let Some(member) = word.strip_prefix("$adtSession.") {
        return SESSION_MEMBERS
            .iter()
            .filter(|(m, _)| starts(m, member))
            .map(|(m, d)| Completion {
                kind: CompletionKind::Variable,
                label: format!("$adtSession.{m}"),
                insert: format!("$adtSession.{m}"),
                detail: Some((*d).to_string()),
            })
            .collect();
    }
    if word.starts_with('$') {
        return Vec::new();
    }

    let command = current_command(&before[..word_start]);

    if let Some(prefix) = word.strip_prefix('-') {
        let Some(cmd) = command.and_then(|c| catalog.command(c)) else {
            return Vec::new();
        };
        return cmd
            .parameters
            .iter()
            .filter(|p| starts(&p.name, prefix))
            .map(|p| Completion {
                kind: CompletionKind::Parameter,
                label: format!("-{}", p.name),
                insert: format!("-{}", p.name),
                detail: Some(if p.is_switch() {
                    "switch".to_string()
                } else {
                    p.ty.clone()
                }),
            })
            .collect();
    }

    // A value right after `-Parameter `.
    if let (Some(cmd), Some(param)) = (
        command.and_then(|c| catalog.command(c)),
        previous_parameter(&before[..word_start]),
    ) {
        if let Some(info) = cmd.param(param) {
            if let Some(set) = &info.validate_set {
                return set
                    .iter()
                    .filter(|v| starts(v, word))
                    .map(|v| Completion {
                        kind: CompletionKind::Value,
                        label: v.clone(),
                        insert: format!("'{v}'"),
                        detail: Some(format!("-{}", info.name)),
                    })
                    .collect();
            }
            if is_path_param(&info.name) {
                return files
                    .iter()
                    .filter(|f| starts(f, word))
                    .map(|f| Completion {
                        kind: CompletionKind::File,
                        label: f.clone(),
                        insert: format!("'{f}'"),
                        detail: Some("in the package".to_string()),
                    })
                    .collect();
            }
        }
        return Vec::new();
    }

    if command.is_none() && !word.is_empty() {
        let lower = word.to_ascii_lowercase();
        let mut found: Vec<Completion> = catalog
            .commands
            .iter()
            .filter(|c| c.name.to_ascii_lowercase().contains(&lower))
            .map(|c| Completion {
                kind: CompletionKind::Command,
                label: c.name.clone(),
                insert: c.name.clone(),
                detail: c.synopsis.clone(),
            })
            .collect();
        // Prefix matches first, then the rest alphabetically.
        found.sort_by_key(|c| {
            (
                !c.label.to_ascii_lowercase().starts_with(&lower),
                c.label.clone(),
            )
        });
        return found;
    }
    Vec::new()
}

fn starts(candidate: &str, prefix: &str) -> bool {
    candidate
        .get(..prefix.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
}

/// The command name the cursor is an argument of, if the statement started with one.
fn current_command(before_word: &str) -> Option<&str> {
    let stmt_start = before_word.rfind(['{', ';', '|', '(']).map_or(0, |i| i + 1);
    let first = before_word[stmt_start..].split_whitespace().next()?;
    (first.contains('-') && !first.starts_with(['-', '$'])).then_some(first)
}

fn previous_parameter(before_word: &str) -> Option<&str> {
    let last = before_word.split_whitespace().last()?;
    last.strip_prefix('-').filter(|p| !p.is_empty())
}

fn is_path_param(name: &str) -> bool {
    matches!(
        name,
        "FilePath" | "Path" | "LiteralPath" | "Transforms" | "Patches"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LATEST, get};

    /// A file name with other letters than English ones is offered when it fits, and is
    /// no harm when it does not.
    #[test]
    fn files_with_other_letters() {
        let complete = |line: &str, col: usize| {
            super::complete(get(LATEST).unwrap(), line, col, &["åäö.msi".into()])
        };
        let line = "Start-ADTMsiProcess -FilePath a";
        assert!(complete(line, line.len()).is_empty());
        let line = "Start-ADTMsiProcess -FilePath å";
        assert_eq!(complete(line, line.len()).len(), 1);
        // A cursor given inside a letter counts as before it.
        complete(line, line.len() - 1);
    }

    fn c(line: &str) -> Vec<Completion> {
        complete(
            get(LATEST).unwrap(),
            line,
            line.len(),
            &["7z2409-x64.msi".into(), "assoc.reg".into()],
        )
    }

    #[test]
    fn command_names_prefix_first() {
        let r = c("Start-ADTMsi");
        assert_eq!(r[0].label, "Start-ADTMsiProcess");
        assert!(r.iter().all(|x| x.kind == CompletionKind::Command));
    }

    #[test]
    fn parameters_of_the_current_command() {
        let r = c("Start-ADTMsiProcess -Fi");
        assert_eq!(r[0].label, "-FilePath");
    }

    #[test]
    fn validate_set_values() {
        let r = c("Start-ADTMsiProcess -Action ");
        let labels: Vec<_> = r.iter().map(|x| x.label.as_str()).collect();
        assert!(
            labels.contains(&"Install") && labels.contains(&"Uninstall"),
            "{labels:?}"
        );
        assert_eq!(r[0].insert, "'Install'");
    }

    #[test]
    fn files_for_path_parameters() {
        let r = c("Start-ADTMsiProcess -Action Install -FilePath 7z");
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].insert, "'7z2409-x64.msi'");
    }

    #[test]
    fn session_members() {
        let r = c("Copy-ADTFile -Path $adtSession.Dir");
        let labels: Vec<_> = r.iter().map(|x| x.label.as_str()).collect();
        assert_eq!(
            labels,
            ["$adtSession.DirFiles", "$adtSession.DirSupportFiles"]
        );
    }

    #[test]
    fn command_inside_a_script_block() {
        let r = c("Invoke-ADTAllUsersRegistryAction -ScriptBlock { Remove-ADTRegistryKey -Rec");
        assert_eq!(r[0].label, "-Recurse");
    }
}
