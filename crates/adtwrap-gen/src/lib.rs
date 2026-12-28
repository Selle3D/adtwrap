//! Renders Invoke-AppDeployToolkit.ps1, config.psd1, detection scripts and documentation.
//!
//! Everything here is text in, text out. Copying files and deciding where they go is
//! the application layer's job.

pub mod commands;
pub mod detect;
pub mod docs;
pub mod per_user;
pub mod prereq;
pub mod ps;
pub mod psd1;
pub mod reg;
pub mod sccm;
pub mod script;
pub mod snippets;
pub mod tagged;

pub use script::{FieldSpan, Script, ScriptOptions};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("template: {0}")]
    Template(String),
}

/// `Igor_Pavlov_7-Zip_24.09_x64_EN_01` from a pattern such as
/// `{vendor}_{name}_{version}_{arch}_{lang}_{rev}`. Anything awkward in a folder or file
/// name becomes `_`.
pub fn package_name(pattern: &str, app: &adtwrap_types::App) -> String {
    // An empty pattern would name every package nothing.
    let pattern = if pattern.trim().is_empty() {
        DEFAULT_PACKAGE_PATTERN
    } else {
        pattern
    };
    let raw = pattern
        .replace("{vendor}", &app.vendor)
        .replace("{name}", &app.name)
        .replace("{version}", &app.version)
        .replace("{arch}", app.arch.as_str())
        .replace("{lang}", &app.lang)
        .replace("{rev}", &app.revision);
    let mut out = String::with_capacity(raw.len());
    for c in raw.chars() {
        let ok = c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | '+');
        let c = if ok { c } else { '_' };
        if !(c == '_' && out.ends_with('_')) {
            out.push(c);
        }
    }
    // Windows drops a dot at the end of a folder's name: the package would have the folder
    // of the one without it.
    let out = out.trim_start_matches('_').trim_end_matches(['_', '.']);
    if out.is_empty() { "package" } else { out }.to_string()
}

pub const DEFAULT_PACKAGE_PATTERN: &str = "{vendor}_{name}_{version}_{arch}_{lang}_{rev}";

#[cfg(test)]
mod tests {
    use super::*;
    use adtwrap_types::App;

    #[test]
    fn a_package_name_is_never_another_folders() {
        let mut app = App::new("Contoso", "App", "1.0");
        app.revision = "01.".into();
        assert_eq!(
            package_name(DEFAULT_PACKAGE_PATTERN, &app),
            "Contoso_App_1.0_x64_EN_01"
        );
        assert_eq!(package_name("{name}", &App::new("V", "..", "1")), "package");
        assert_eq!(
            package_name("{name}", &App::new("V", "???", "1")),
            "package"
        );
    }

    #[test]
    fn package_names_are_folder_safe() {
        let app = App::new("Igor Pavlov", "7-Zip", "24.09");
        assert_eq!(
            package_name(DEFAULT_PACKAGE_PATTERN, &app),
            "Igor_Pavlov_7-Zip_24.09_x64_EN_01"
        );
        let app = App::new("Notepad++ Team", "Notepad++: Editor", "8.8.5");
        assert_eq!(
            package_name("{vendor}_{name}_{version}", &app),
            "Notepad++_Team_Notepad++_Editor_8.8.5"
        );
    }
}
