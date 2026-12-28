//! Review and approval of a build. The approval holds the SHA-256 of the build's manifest,
//! which lists every file of `Release\PSADT` with its own SHA-256 and holds one of the
//! detection and delivery settings; publishing checks the files and those settings against
//! the manifest and, where the company requires it, the manifest against the approval. A new build is not approved until someone approves it again.

use std::path::Path;

use adtwrap_core::ProjectDir;
use adtwrap_workspace::approval::Approval;
use adtwrap_workspace::index::MANIFEST;
use adtwrap_workspace::{Company, PackagePath};
use serde::Serialize;

use crate::{Env, Error, Result};

/// Where a package stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum State {
    NotBuilt,
    /// Built; nobody has approved this build. `built_by` built it.
    NotApproved {
        built_by: String,
        /// The Windows account that built it; empty for a build from before accounts.
        built_account: String,
    },
    Approved {
        approval: Approval,
    },
    /// An earlier build was approved; this one, or a file of it, is not.
    Stale {
        approval: Approval,
        built_by: String,
        built_account: String,
    },
}

/// Who built the package and when, as its manifest says.
#[derive(serde::Deserialize)]
struct Built {
    #[serde(default)]
    packager: String,
    #[serde(default)]
    built_at: String,
    #[serde(default)]
    account: String,
}

fn manifest_path(package: &PackagePath) -> std::path::PathBuf {
    package.release_detection().join(MANIFEST)
}

fn package_of(company: &Company, project_dir: &Path) -> Result<PackagePath> {
    let pd = ProjectDir::open(project_dir)?;
    PackagePath::from_project_dir(&company.root, &pd.root).ok_or_else(|| {
        Error::Other(format!(
            "{} is not a Project folder inside {}",
            pd.root.display(),
            company.root.display()
        ))
    })
}

/// The build's manifest: its SHA-256 and who built it. `None` before a build.
fn built(package: &PackagePath) -> Option<(String, Built)> {
    let path = manifest_path(package);
    let text = std::fs::read_to_string(&path).ok()?;
    let b: Built = serde_json::from_str(&text).ok()?;
    let sha = adtwrap_inspect::sha256_file(&path).ok()?;
    Some((sha, b))
}

pub fn state_of(package: &PackagePath) -> State {
    let Some((sha, b)) = built(package) else {
        return State::NotBuilt;
    };
    match adtwrap_workspace::approval::read(package) {
        Some(a) if a.manifest_sha256.eq_ignore_ascii_case(&sha) => State::Approved { approval: a },
        Some(a) => State::Stale {
            approval: a,
            built_by: b.packager,
            built_account: b.account,
        },
        None => State::NotApproved {
            built_by: b.packager,
            built_account: b.account,
        },
    }
}

/// Where the package in `project_dir` stands.
pub fn state(company: &Company, project_dir: &Path) -> Result<State> {
    Ok(state_of(&package_of(company, project_dir)?))
}

/// Whether the company requires an approval by someone else before publishing.
pub fn required(company: &Company) -> bool {
    company.config.require_approval.unwrap_or(false)
}

/// Approves the current build of the package in `project_dir` as `env.user`. Where the
/// company requires approval, the packager who built it cannot approve it.
pub fn approve(company: &Company, project_dir: &Path, note: &str, env: &Env) -> Result<Approval> {
    let pd = ProjectDir::open(project_dir)?;
    let _lock = crate::hold(&pd.root, env)?;
    let package = package_of(company, project_dir)?;
    let Some((sha, b)) = built(&package) else {
        return Err(Error::Other("build the package before approving it".into()));
    };
    // Accounts from the process token, not the names from %USERNAME%, which anyone can set.
    // A build from before accounts were recorded is built again first.
    if required(company) && (b.account.is_empty() || same_account(&b.account, &env.account)) {
        if b.account.is_empty() {
            return Err(Error::Other(
                "build the package again before approving it: this build does not say which account built it".into(),
            ));
        }
        return Err(Error::Other(format!(
            "{} built this package; the company requires someone else to approve it",
            b.packager
        )));
    }
    // What the reviewer sees in the project must be what the build, and so the approval, holds.
    if required(company) {
        crate::publish::check_delivery(&pd.project, &package)?;
    }
    let a = Approval {
        by: env.user.clone(),
        at: env.datetime.clone(),
        note: note.trim().to_string(),
        manifest_sha256: sha,
        built_by: b.packager,
        built_at: b.built_at,
        account: env.account.clone(),
        built_account: b.account,
    };
    adtwrap_workspace::approval::write(&package, &a)?;
    crate::new::update_index(company, &package);
    crate::test::refresh_report(&pd, &package)?;
    Ok(a)
}

fn same_account(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

/// Stops a publish the company requires an approval for when the current build has none.
pub(crate) fn check_publish(company: &Company, package: &PackagePath) -> Result<()> {
    if !required(company) {
        return Ok(());
    }
    match state_of(package) {
        State::Approved { .. } => Ok(()),
        State::Stale { approval, .. } => Err(Error::Other(format!(
            "the company requires an approval before publishing; {} approved an earlier build, not this one. Have it approved again.",
            approval.by
        ))),
        _ => Err(Error::Other(
            "the company requires an approval before publishing; have someone other than the packager who built it approve it (Publish step, or adtwrap approve)".into(),
        )),
    }
}

/// One line for the packaging report.
pub(crate) fn report_line(package: &PackagePath) -> String {
    match state_of(package) {
        State::NotBuilt => "Not built yet.".into(),
        State::NotApproved { .. } => "Not approved yet.".into(),
        State::Approved { approval: a } => format!(
            "Approved by {} on {}{}. The approval covers the build of {} by {} (manifest SHA-256 `{}`); a new build needs a new approval.",
            a.by,
            a.at.get(..16).unwrap_or(&a.at).replace('T', " "),
            if a.note.is_empty() {
                String::new()
            } else {
                format!(": {}", a.note)
            },
            a.built_at
                .get(..16)
                .unwrap_or(&a.built_at)
                .replace('T', " "),
            a.built_by,
            a.manifest_sha256
        ),
        State::Stale { approval: a, .. } => format!(
            "Not approved: {} approved an earlier build ({}), not this one.",
            a.by,
            a.built_at
                .get(..16)
                .unwrap_or(&a.built_at)
                .replace('T', " ")
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (tempfile::TempDir, Company, PackagePath) {
        let tmp = tempfile::tempdir().unwrap();
        let company = Company::init("Contoso", &tmp.path().join("Contoso")).unwrap();
        let p = PackagePath::new(&company.root, "V", "App", "1.0").unwrap();
        let project = adtwrap_types::Project::new(adtwrap_types::App::new("V", "App", "1.0"));
        p.create(project, adtwrap_gen::docs::NOTES_TEMPLATE)
            .unwrap();
        (tmp, company, p)
    }

    fn build(p: &PackagePath, by: &str, at: &str) {
        std::fs::create_dir_all(p.release_detection()).unwrap();
        let project = ProjectDir::open(&p.project()).unwrap().project;
        let delivery = crate::build::delivery_sha256(&project);
        std::fs::write(
            manifest_path(p),
            format!(
                r#"{{"packager":"{by}","built_at":"{at}","account":"TEST\\{by}","delivery_sha256":"{delivery}","files":[]}}"#
            ),
        )
        .unwrap();
    }

    fn env(user: &str) -> Env {
        let mut e = Env::fixed(user, "2026-11-19");
        e.datetime = "2026-11-19T10:00:00+01:00".into();
        e
    }

    #[test]
    fn an_approval_covers_one_build() {
        let (_tmp, company, p) = setup();
        let dir = p.project();
        assert_eq!(state(&company, &dir).unwrap(), State::NotBuilt);
        assert!(approve(&company, &dir, "", &env("B")).is_err());

        build(&p, "A", "2026-11-19T09:00:00+01:00");
        assert!(
            matches!(state(&company, &dir).unwrap(), State::NotApproved { built_by, .. } if built_by == "A")
        );
        // Without the company's rule, the packager may approve their own build.
        let a = approve(&company, &dir, " looks good ", &env("A")).unwrap();
        assert_eq!((a.by.as_str(), a.note.as_str()), ("A", "looks good"));
        assert!(matches!(
            state(&company, &dir).unwrap(),
            State::Approved { .. }
        ));
        check_publish(&company, &p).unwrap();
        assert!(report_line(&p).starts_with("Approved by A on 2026-11-19 10:00: looks good."));

        // A new build is not approved.
        build(&p, "A", "2026-11-19T11:00:00+01:00");
        assert!(matches!(
            state(&company, &dir).unwrap(),
            State::Stale { .. }
        ));
        assert!(report_line(&p).starts_with("Not approved: A approved an earlier build"));
    }

    #[test]
    fn the_company_can_require_four_eyes() {
        let (_tmp, mut company, p) = setup();
        company.config.require_approval = Some(true);
        let dir = p.project();
        build(&p, "A. Selle", "2026-11-19T09:00:00+01:00");
        let err = check_publish(&company, &p).unwrap_err().to_string();
        assert!(err.contains("requires an approval"), "{err}");
        let err = approve(&company, &dir, "", &env("a. selle"))
            .unwrap_err()
            .to_string();
        assert!(err.contains("someone else"), "{err}");
        // A name set in %USERNAME% does not change the account the process runs as.
        let mut spoofed = env("B. Reviewer");
        spoofed.account = r"TEST\A. Selle".into();
        let err = approve(&company, &dir, "", &spoofed)
            .unwrap_err()
            .to_string();
        assert!(err.contains("someone else"), "{err}");
        // A build that does not say which account made it is built again first.
        std::fs::write(
            manifest_path(&p),
            r#"{"packager":"A. Selle","built_at":"2026-11-19T09:00:00+01:00","files":[]}"#,
        )
        .unwrap();
        let err = approve(&company, &dir, "", &env("B. Reviewer"))
            .unwrap_err()
            .to_string();
        assert!(err.contains("build the package again"), "{err}");
        build(&p, "A. Selle", "2026-11-19T09:00:00+01:00");
        // Nor one whose settings the reviewer sees otherwise than they were built.
        let as_built = ProjectDir::open(&dir).unwrap().project;
        let mut project = as_built.clone();
        project.intune.requirement_scripts.push(Default::default());
        crate::save_project(&dir, &project).unwrap();
        let err = approve(&company, &dir, "", &env("B. Reviewer"))
            .unwrap_err()
            .to_string();
        assert!(err.contains("changed after the build"), "{err}");
        crate::save_project(&dir, &as_built).unwrap();
        approve(&company, &dir, "", &env("B. Reviewer")).unwrap();
        check_publish(&company, &p).unwrap();
        // A file changed after the approval changes the manifest too, at the next build;
        // a manifest changed by hand is caught at once.
        std::fs::write(
            manifest_path(&p),
            r#"{"packager":"A. Selle","built_at":"2026-11-19T09:00:00+01:00","files":[1]}"#,
        )
        .unwrap();
        let err = check_publish(&company, &p).unwrap_err().to_string();
        assert!(
            err.contains("B. Reviewer approved an earlier build"),
            "{err}"
        );
    }
}
