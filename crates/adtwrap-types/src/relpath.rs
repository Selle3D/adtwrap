//! Paths a project or company file names, such as `app.icon`, checked before anything
//! touches the disk.
//!
//! These files live on a shared folder that many people can write. A value like
//! `\\attacker\share\icon.png` would make Windows authenticate to that server the moment
//! adtwrap looked at it, handing over the packager's NTLM hash, and `..\..\` would reach
//! outside the folder the value belongs to. So a path must be relative, stay inside its
//! folder and name nothing Windows treats specially. The check is purely textual, so it
//! runs before any file system call.

/// Why `rel` is not a plain relative path inside its folder, or `None` when it is.
pub fn relative_path_problem(rel: &str) -> Option<&'static str> {
    if rel.trim().is_empty() {
        return Some("is empty");
    }
    if rel.starts_with(['\\', '/']) {
        // `\\server\share`, `\\?\`, `\\.\` and root-relative `\dir`.
        return Some("must be relative to its folder, not a network, device or absolute path");
    }
    if rel.contains(':') {
        // `C:\`, drive-relative `C:dir` and alternate data streams.
        return Some("must be relative to its folder, without a drive or `:`");
    }
    if rel.contains(['*', '?', '"', '<', '>', '|']) || rel.chars().any(char::is_control) {
        return Some("contains a character Windows does not allow in file names");
    }
    for part in rel.split(['\\', '/']) {
        // Windows drops trailing dots and spaces, so `.. ` and `...` mean `..`.
        let trimmed = part.trim_end_matches(['.', ' ']);
        if trimmed.is_empty() && !part.is_empty() && part != "." {
            return Some("must not use `..` to leave its folder");
        }
        if is_device_name(trimmed) {
            return Some("names a Windows device such as CON or NUL");
        }
    }
    None
}

/// Why `name` is not a plain folder name (no separators at all), or `None` when it is.
pub fn plain_name_problem(name: &str) -> Option<&'static str> {
    if name.contains(['\\', '/']) {
        return Some("must be a folder name, not a path");
    }
    if name.trim_end_matches(['.', ' ']).is_empty() {
        return Some("is not a folder name");
    }
    relative_path_problem(name)
}

/// `s` (a vendor or application name) as one folder of a path: what Windows does not allow
/// becomes `_`, and so do the separators, so that it is neither several folders nor `..`.
pub fn folder_part(s: &str) -> String {
    let part: String = s
        .trim()
        .chars()
        .map(|c| {
            if r#"<>:"/\|?*"#.contains(c) || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    let part = part.trim_end_matches(['.', ' ']);
    if part.is_empty() || is_device_name(part) {
        return format!("_{part}");
    }
    part.to_string()
}

/// `CON`, `NUL`, `COM1` and friends, with or without an extension.
fn is_device_name(part: &str) -> bool {
    let stem = part.split('.').next().unwrap_or_default().trim_end();
    let upper = stem.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || ["COM", "LPT"].iter().any(|p| {
        upper.strip_prefix(p).is_some_and(|n| {
            matches!(
                n,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_one_folder_of_a_path() {
        for (name, folder) in [
            ("Igor Pavlov", "Igor Pavlov"),
            (r"..\..\Other", ".._.._Other"),
            ("..", "_"),
            ("Acme Inc.", "Acme Inc"),
            ("A/B: C", "A_B_ C"),
            ("con", "_con"),
            (" ", "_"),
        ] {
            assert_eq!(folder_part(name), folder, "{name:?}");
        }
    }

    #[test]
    fn plain_relative_paths_pass() {
        for ok in [
            "Assets/AppIcon.png",
            r"Assets\AppIcon.png",
            "icon.png",
            r".\Assets\icon.png",
            "Assets/con-tro.png",
            "my console.ico",
        ] {
            assert_eq!(relative_path_problem(ok), None, "{ok}");
        }
    }

    #[test]
    fn escaping_and_remote_paths_fail() {
        for bad in [
            r"\\attacker\share\icon.png",
            "//attacker/share/icon.png",
            r"\\?\UNC\attacker\share\icon.png",
            r"\\.\pipe\x",
            r"\Windows\icon.png",
            r"C:\icon.png",
            "C:icon.png",
            "icon.png:stream",
            r"..\..\Other\icon.png",
            "Assets/../../x.png",
            r"Assets\.. \x.png",
            r"Assets\...\x.png",
            "NUL",
            r"Assets\con.png",
            "COM1.ico",
            "lpt9",
            "",
            "  ",
            "a*b.png",
        ] {
            assert!(relative_path_problem(bad).is_some(), "{bad:?} passed");
        }
    }

    #[test]
    fn names_have_no_separators() {
        assert_eq!(plain_name_problem("Contoso Standard"), None);
        for bad in ["a/b", r"a\b", "..", ".", r"\\server\share", "C:x", "nul"] {
            assert!(plain_name_problem(bad).is_some(), "{bad:?} passed");
        }
    }
}
