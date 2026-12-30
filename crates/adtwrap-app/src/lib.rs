//! The application layer shared by the command line and the window.
//!
//! Every operation a user can trigger lives here: creating a package from an installer,
//! importing an installer into a package, validating, building a release and starting a
//! new version. Nothing here prints; progress goes to a [`Log`] callback and results come
//! back as values, so the CLI and the window present the same behaviour.

use std::path::{Path, PathBuf};

pub use adtwrap_types::Diagnostic;

pub mod approval;
pub mod attest;
mod build;
pub mod cleanup;
#[cfg(windows)]
#[allow(unsafe_code)]
mod cms;
mod env;
pub mod intune;
pub mod msi_checks;
mod msix_deps;
mod new;
pub mod prereq;
pub mod project;
pub mod publish;
mod resolved;
mod review;
pub mod reviewers;
pub mod session;
pub mod sign;
pub mod test;
pub mod tools;
pub mod trust;
pub mod upgrade_preview;
pub mod winget;

pub use adtwrap_gen::docs::{CheckResult, TestRun};
pub use adtwrap_runner::Step;
pub use build::{BuildOptions, BuildReport, UNSIGNED_SCCM_DETECTION, build, built_text};
pub use env::Env;
pub use new::{NewPackage, NewRequest, import_installer, import_variant, new_package, new_version};
pub use project::{Preview, preview, save_project, save_project_since};
pub use session::{
    SessionOptions, SessionStatus, SessionStep, session_connect, session_end, session_start,
    session_status, session_step, session_update_package, stop_sandboxes,
};
pub use test::{
    Check, FOOTPRINT_IGNORE, Place, TestOptions, apply_test_findings, built_versions,
    company_ignore, footprint_ignore, footprint_of_file, ignore_for_company, rejudge_tests,
    set_company_ignore, test, test_runs,
};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Core(#[from] adtwrap_core::Error),
    #[error(transparent)]
    Workspace(#[from] adtwrap_workspace::Error),
    #[error(transparent)]
    Inspect(#[from] adtwrap_inspect::Error),
    #[error(transparent)]
    Gen(#[from] adtwrap_gen::Error),
    #[error(transparent)]
    Psadt(#[from] adtwrap_psadt::Error),
    #[error(transparent)]
    Runner(#[from] adtwrap_runner::Error),
    #[error("{0}: {1}")]
    Io(String, std::io::Error),
    #[error("the project has {0} error(s); fix them before building")]
    Invalid(usize, Vec<Diagnostic>),
    #[error("{0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, Error>;

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The SHA-256 of `bytes`, in hexadecimal.
pub(crate) fn sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    hex(&Sha256::digest(bytes))
}

/// 16 random bytes in hexadecimal.
#[cfg(windows)]
pub(crate) use cms::random_id;
#[cfg(not(windows))]
pub(crate) fn random_id() -> Result<String> {
    Err(Error::Other("only on Windows".into()))
}

pub(crate) fn io(what: impl AsRef<Path>) -> impl FnOnce(std::io::Error) -> Error {
    let what = what.as_ref().display().to_string();
    move |e| Error::Io(what, e)
}

/// Holds the package's lock while an operation writes to it, so a command-line run does
/// not write over a package someone else has open; see [`adtwrap_workspace::lock::hold`].
pub(crate) fn hold(project_root: &Path, env: &Env) -> Result<adtwrap_workspace::lock::Hold> {
    Ok(adtwrap_workspace::lock::hold(
        project_root,
        &env.lock_info(),
    )?)
}

/// Receives one line of progress at a time.
pub type Log<'a> = &'a mut dyn FnMut(&str);

/// Validates a project folder against the catalog of the PSADT version it builds with,
/// and, inside a company, the functions of the company's extension module.
pub fn validate(
    settings: &adtwrap_workspace::Settings,
    project_dir: &Path,
) -> Result<Vec<Diagnostic>> {
    let pd = adtwrap_core::ProjectDir::open(project_dir)?;
    let company = company_for(settings, &pd.root)
        .and_then(|c| adtwrap_workspace::Company::open(&c.name, &c.root).ok());
    let catalog = match &company {
        Some(c) => catalog_for(settings, c, Some(&pd.project)),
        None => adtwrap_catalog::get_or_latest(&settings.psadt.default_version).clone(),
    };
    Ok(crate::msi_checks::validate_all(
        &pd.project,
        &catalog,
        &pd.root,
        &pd.package_files(),
    ))
}

/// The template a package is built with: its own choice, else the company's default.
/// `None` for the built-in one.
pub fn template_of(
    company: &adtwrap_workspace::Company,
    project: &adtwrap_types::Project,
) -> Option<String> {
    project
        .template
        .clone()
        .or_else(|| company.config.default_template.clone())
        .filter(|t| t != adtwrap_workspace::template::BUILTIN)
}

/// The commands a package of `company` can use as steps: the toolkit's, for the version
/// the company builds with, and the functions of the extension module the package gets
/// (its template's, else the company's). Without `project`, the company's default
/// template decides.
pub fn catalog_for(
    settings: &adtwrap_workspace::Settings,
    company: &adtwrap_workspace::Company,
    project: Option<&adtwrap_types::Project>,
) -> adtwrap_types::Catalog {
    let settings = effective(settings, company);
    let base = adtwrap_catalog::get_or_latest(&settings.psadt.default_version);
    let template = match project {
        Some(p) => template_of(company, p),
        None => company
            .config
            .default_template
            .clone()
            .filter(|t| t != adtwrap_workspace::template::BUILTIN),
    };
    let extra = company
        .extensions_in_use(template.as_deref())
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map(|text| adtwrap_catalog::extensions::commands_in(&text))
        .unwrap_or_default();
    adtwrap_catalog::extensions::with(base, extra)
}

/// The packager's settings with what the company has decided for everyone laid over them:
/// the deployment tools it uses and the toolkit version its packages are built with. What
/// the company does not say stays the packager's own choice.
pub fn effective(
    settings: &adtwrap_workspace::Settings,
    company: &adtwrap_workspace::Company,
) -> adtwrap_workspace::Settings {
    let mut s = settings.clone();
    let tools = &company.config.features;
    s.features.intune = tools.intune.unwrap_or(s.features.intune);
    s.features.sccm = tools.sccm.unwrap_or(s.features.sccm);
    s.features.workspaceone = tools.workspaceone.unwrap_or(s.features.workspaceone);
    if let Some(version) = company
        .config
        .psadt_version
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
    {
        s.psadt.default_version = version.to_string();
    }
    s
}

/// Finds the company whose root holds `path`, if any.
pub fn company_for(
    settings: &adtwrap_workspace::Settings,
    path: &Path,
) -> Option<adtwrap_workspace::settings::CompanyRef> {
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    settings
        .companies
        .iter()
        .filter(|c| {
            let root = std::fs::canonicalize(&c.root).unwrap_or_else(|_| c.root.clone());
            path.starts_with(&root)
        })
        .max_by_key(|c| c.root.components().count())
        .cloned()
}

/// The PSADT cache in use: the setting, or `%LOCALAPPDATA%\adtwrap-cache`.
pub fn cache_dir(settings: &adtwrap_workspace::Settings) -> PathBuf {
    settings
        .paths
        .psadt_cache
        .clone()
        .unwrap_or_else(adtwrap_psadt::default_cache)
}

/// The built-in snippets followed by the company's own (`.adtwrap\snippets\*.toml`), and a
/// line for each company file that could not be read.
pub fn snippets(
    company: Option<&adtwrap_workspace::Company>,
) -> (Vec<adtwrap_gen::snippets::Snippet>, Vec<String>) {
    let mut list = adtwrap_gen::snippets::builtin();
    let mut problems = Vec::new();
    if let Some(c) = company {
        let dir = c.meta_dir().join("snippets");
        let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.extension()
                    .is_some_and(|x| x.eq_ignore_ascii_case("toml"))
            })
            .collect();
        files.sort();
        for f in files {
            match std::fs::read_to_string(&f)
                .map_err(|e| e.to_string())
                .and_then(|t| adtwrap_gen::snippets::parse(&t))
            {
                Ok(mut more) => {
                    for s in &mut more {
                        if s.group.is_empty() {
                            s.group = c.name.clone();
                        }
                    }
                    list.extend(more);
                }
                Err(e) => problems.push(format!("{}: {e}", f.display())),
            }
        }
    }
    (list, problems)
}
