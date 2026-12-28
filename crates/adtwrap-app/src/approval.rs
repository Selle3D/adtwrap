//! Review and approval of a build. The approval holds the SHA-256 of the build's manifest,
//! which lists every file of `Release\PSADT` with its own SHA-256 and holds one of the
//! detection and delivery settings; publishing checks the files and those settings against
//! the manifest and, where the company requires it, the manifest against the approval. A new
//! build is not approved until someone approves it again.
//!
//! Every packager can write in the package folder, where the approval lies. So where the
//! company requires one, the reviewer signs it with a certificate of their own, and it
//! counts only when that certificate is in the company's list ([`crate::reviewers`]), it was
//! signed for this company, package and manifest, and the reviewer's account in the list is
//! not the one that built it.
//!
//! Before it is signed, the build is made again on the reviewer's computer and compared
//! ([`crate::review`]), and it must be the build and the project the reviewer was shown.
//!
//! What this does not do: the manifest's word for who built it is not signed. A listed
//! reviewer who names someone else as the builder of their own package can approve it. An
//! earlier build that was approved stays approved if it is put back.

use std::path::Path;

use adtwrap_core::ProjectDir;
use adtwrap_workspace::approval::Approval;
use adtwrap_workspace::company::Reviewer;
use adtwrap_workspace::{Company, PackagePath, Settings};
use serde::Serialize;

use crate::publish::BuiltManifest;
use crate::resolved::Tool;
use crate::{Env, Error, Result};

/// What a signed approval says it is, so that nothing else the reviewer signs passes for one.
const FORMAT: &str = "adtwrap approval 1";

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
    /// There is an approval of this build, but it does not count as the company requires:
    /// `why`.
    Unverified {
        approval: Approval,
        why: String,
        built_by: String,
        built_account: String,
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

/// Where the package stands. `Approved` is only said of an approval that counts: where the
/// company requires one, a signed one, with the reviewer as the company lists them.
pub fn state_of(company: &Company, package: &PackagePath) -> State {
    BuiltManifest::read(package).map_or(State::NotBuilt, |m| state_with(company, package, &m))
}

fn state_with(company: &Company, package: &PackagePath, manifest: &BuiltManifest) -> State {
    let Ok(b) = serde_json::from_str::<Built>(&manifest.text) else {
        return State::NotBuilt;
    };
    let Some((mut a, bytes)) = adtwrap_workspace::approval::read_bytes(package) else {
        return State::NotApproved {
            built_by: b.packager,
            built_account: b.account,
        };
    };
    if !a.manifest_sha256.eq_ignore_ascii_case(&manifest.sha256()) {
        return State::Stale {
            approval: a,
            built_by: b.packager,
            built_account: b.account,
        };
    }
    if required(company) {
        let signature = adtwrap_workspace::approval::read_signature(package);
        match verified(
            company,
            package,
            &a,
            &bytes,
            signature.as_deref(),
            &b.account,
        ) {
            Ok(r) => {
                a.by.clone_from(&r.name);
                a.account.clone_from(&r.account);
            }
            Err(why) => {
                return State::Unverified {
                    approval: a,
                    why,
                    built_by: b.packager,
                    built_account: b.account,
                };
            }
        }
    }
    State::Approved { approval: a }
}

/// The reviewer whose signature makes `a`, read from `bytes`, count for this package, built
/// by the account `built_account`; or why it does not.
fn verified<'a>(
    company: &'a Company,
    package: &PackagePath,
    a: &Approval,
    bytes: &[u8],
    signature: Option<&[u8]>,
    built_account: &str,
) -> std::result::Result<&'a Reviewer, String> {
    let (Some(id), false) = (
        company.config.company_id.as_deref(),
        company.config.reviewers.is_empty(),
    ) else {
        return Err(NO_REVIEWERS.into());
    };
    let signature = signature.ok_or("the approval is not signed")?;
    let by = verify_signature(bytes, signature)
        .ok_or("the approval was changed after it was signed, or its signature is not whole")?;
    let listed: Vec<&Reviewer> = company
        .config
        .reviewers
        .iter()
        .filter(|r| {
            r.certificate_sha256
                .eq_ignore_ascii_case(&by.certificate_sha256)
        })
        .collect();
    let Some(reviewer) = listed.first() else {
        return Err(
            "the approval is signed with a certificate that is not in the company's list of reviewers"
                .into(),
        );
    };
    if !by.in_date {
        return Err(format!(
            "the certificate {} signed the approval with is not in date",
            reviewer.name
        ));
    }
    if a.format != FORMAT
        || a.company_id != id
        || !a.package.eq_ignore_ascii_case(&package_id(package))
    {
        return Err(format!(
            "{} signed the approval for another package or company",
            reviewer.name
        ));
    }
    if built_account.trim().is_empty() {
        return Err("the build does not say which account built it".into());
    }
    // Listed twice under two accounts by hand, the certificate is both of them.
    if listed
        .iter()
        .any(|r| same_account(&r.account, built_account))
    {
        return Err(format!(
            "{} built this package too; the company requires someone else to approve it",
            reviewer.name
        ));
    }
    Ok(reviewer)
}

const NO_REVIEWERS: &str = "the company lists no reviewers; someone who may change its settings adds them (Settings, Publishing, or adtwrap reviewer add)";

/// `Vendor\App\Version`, the package's folder in the company.
fn package_id(p: &PackagePath) -> String {
    format!("{}\\{}\\{}", p.vendor, p.app, p.version)
}

#[cfg(windows)]
use crate::cms::{Signer, verify as verify_signature};

/// Signatures are made and checked by Windows; elsewhere none counts.
#[cfg(not(windows))]
mod elsewhere {
    use crate::{Error, Result};
    pub struct SignedBy {
        pub certificate_sha256: String,
        pub in_date: bool,
    }
    pub fn verify_signature(_: &[u8], _: &[u8]) -> Option<SignedBy> {
        None
    }
    pub struct Signer;
    impl Signer {
        pub fn mine(_: &[&str]) -> Result<Option<Self>> {
            Ok(None)
        }
        pub fn sign(&self, _: &[u8]) -> Result<Vec<u8>> {
            Err(Error::Other("only on Windows".into()))
        }
    }
}
#[cfg(not(windows))]
use elsewhere::{Signer, verify_signature};

/// Where the package in `project_dir` stands.
pub fn state(company: &Company, project_dir: &Path) -> Result<State> {
    Ok(state_of(company, &package_of(company, project_dir)?))
}

/// Whether `account` is one of the company's reviewers.
pub fn listed(company: &Company, account: &str) -> bool {
    company
        .config
        .reviewers
        .iter()
        .any(|r| same_account(&r.account, account))
}

/// Whether the company requires an approval by someone else before publishing.
pub fn required(company: &Company) -> bool {
    company.config.require_approval.unwrap_or(false)
}

/// What the reviewer was shown, so that an approval is of that and nothing put there since.
#[derive(Debug, Clone, Copy, Default)]
pub struct Shown<'a> {
    /// The SHA-256 of the manifest, as [`about`] gave it.
    pub manifest_sha256: Option<&'a str>,
    pub project: Option<&'a adtwrap_types::Project>,
}

/// What a reviewer is told of the build beside the project.
#[derive(Debug, Clone, Default, Serialize)]
pub struct About {
    pub manifest_sha256: String,
    /// The toolkit it was built with and what the dependencies named by package are in the
    /// tools, one line each.
    pub lines: Vec<String>,
}

/// The current build of the package in `project_dir`; empty before the first.
pub fn about(company: &Company, project_dir: &Path) -> Result<About> {
    let package = package_of(company, project_dir)?;
    let Ok(m) = BuiltManifest::read(&package) else {
        return Ok(About::default());
    };
    let version = serde_json::from_str::<serde_json::Value>(&m.text)
        .ok()
        .and_then(|v| Some(v["psadt"]["version"].as_str()?.to_string()));
    let own = company
        .config
        .psadt_version
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty());
    let mut lines: Vec<String> = version
        .map(|v| match own.filter(|own| *own != v) {
            Some(own) => {
                format!("Built with PSAppDeployToolkit {v}, not {own} as the company has decided")
            }
            None => format!("Built with PSAppDeployToolkit {v}"),
        })
        .into_iter()
        .collect();
    lines.extend(
        crate::resolved::built(&m)
            .map(|t| crate::resolved::lines(&t))
            .unwrap_or_default(),
    );
    // Text from the packager's files: no line breaks or terminal codes in it.
    for l in &mut lines {
        l.retain(|c| !c.is_control());
    }
    Ok(About {
        manifest_sha256: m.sha256(),
        lines,
    })
}

/// Approves the current build of the package in `project_dir` as `env.user`. Where the
/// company requires approval, the packager who built it cannot approve it, and the approval is
/// signed with the reviewer's certificate, which is in the user's own store, once the build
/// is found to be what the project gives.
pub fn approve(
    settings: &Settings,
    company: &Company,
    project_dir: &Path,
    note: &str,
    shown: Shown<'_>,
    env: &Env,
) -> Result<Approval> {
    approve_with(
        company,
        project_dir,
        note,
        shown,
        env,
        |pd, package, manifest| {
            // Now rather than at the publish: for the tools in use.
            let settings = &crate::effective(settings, company);
            for (used, tool) in [
                (settings.features.intune, Tool::Intune),
                (settings.features.sccm, Tool::ConfigMgr),
            ] {
                if used {
                    let project = &pd.project;
                    crate::resolved::checked(settings, company, package, project, manifest, tool)?;
                }
            }
            crate::review::compare(
                settings,
                company,
                pd,
                package,
                manifest,
                env,
                crate::review::For::Approval,
            )
        },
        Signer::mine,
    )
}

fn approve_with(
    company: &Company,
    project_dir: &Path,
    note: &str,
    shown: Shown<'_>,
    env: &Env,
    compare: impl FnOnce(&ProjectDir, &PackagePath, &BuiltManifest) -> Result<()>,
    signer: impl FnOnce(&[&str]) -> Result<Option<Signer>>,
) -> Result<Approval> {
    let pd = ProjectDir::open(project_dir)?;
    let _lock = crate::hold(&pd.root, env)?;
    let package = package_of(company, project_dir)?;
    let not_built = || Error::Other("build the package before approving it".into());
    let manifest = BuiltManifest::read(&package).map_err(|_| not_built())?;
    let b: Built = serde_json::from_str(&manifest.text).map_err(|_| not_built())?;
    if shown
        .manifest_sha256
        .is_some_and(|s| !s.eq_ignore_ascii_case(&manifest.sha256()))
    {
        return Err(Error::Other(
            "the package was built again since it was shown here; look at it again before approving it".into(),
        ));
    }
    if shown
        .project
        .is_some_and(|p| adtwrap_core::to_toml(p) != adtwrap_core::to_toml(&pd.project))
    {
        return Err(Error::Other(
            "adtwrap.toml is not the project shown here: it was changed since the package was opened. Open the package again and look at it before approving it".into(),
        ));
    }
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
        crate::publish::check_delivery(&pd.project, &manifest)?;
    }
    let mut a = Approval {
        by: env.user.clone(),
        at: env.datetime.clone(),
        note: note.trim().to_string(),
        manifest_sha256: manifest.sha256(),
        built_by: b.packager,
        built_at: b.built_at,
        account: env.account.clone(),
        built_account: b.account,
        ..Default::default()
    };
    if required(company) {
        let mine: Vec<&Reviewer> = company
            .config
            .reviewers
            .iter()
            .filter(|r| same_account(&r.account, &env.account))
            .collect();
        let (Some(id), Some(me)) = (&company.config.company_id, mine.first()) else {
            return Err(Error::Other(if company.config.reviewers.is_empty() {
                NO_REVIEWERS.into()
            } else {
                format!(
                    "{} is not one of the company's reviewers; someone who may change its settings adds you (Settings, Publishing, or adtwrap reviewer add)",
                    env.account
                )
            }));
        };
        a.by.clone_from(&me.name);
        a.format = FORMAT.into();
        a.company_id.clone_from(id);
        a.package = package_id(&package);
        compare(&pd, &package, &manifest)?;
        let certificates: Vec<&str> = mine.iter().map(|r| r.certificate_sha256.as_str()).collect();
        let signer = signer(&certificates)?.ok_or_else(|| {
            Error::Other(
                "the certificate the company lists for you is not on this computer; approve where you made it, or make one here and have it added to the list".into(),
            )
        })?;
        let bytes = adtwrap_workspace::approval::to_bytes(&a);
        let signature = signer.sign(&bytes)?;
        // One that does not count, with a certificate out of date for one, is not written: a
        // colleague's that does may be there.
        verified(
            company,
            &package,
            &a,
            &bytes,
            Some(&signature),
            &a.built_account,
        )
        .map_err(|why| Error::Other(format!("the approval would not count: {why}")))?;
        adtwrap_workspace::approval::write_signed(&package, &bytes, Some(&signature))?;
    } else {
        adtwrap_workspace::approval::write(&package, &a)?;
    }
    crate::new::update_index(company, &package);
    crate::test::refresh_report(&pd, &package)?;
    Ok(a)
}

fn same_account(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

/// Stops a publish the company requires an approval for when the current build has none.
pub(crate) fn check_publish(
    company: &Company,
    package: &PackagePath,
    manifest: &BuiltManifest,
) -> Result<()> {
    if !required(company) {
        return Ok(());
    }
    if company.config.reviewers.is_empty() {
        return Err(Error::Other(format!(
            "the company requires an approval before publishing, but {NO_REVIEWERS}"
        )));
    }
    match state_with(company, package, manifest) {
        State::Approved { .. } => Ok(()),
        State::Unverified { why, .. } => Err(Error::Other(format!(
            "the company requires an approval before publishing, and this one does not count: {why}. Have it approved again."
        ))),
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
pub(crate) fn report_line(company: &Company, package: &PackagePath) -> String {
    match state_of(company, package) {
        State::Unverified { why, .. } => format!("Not approved: {why}."),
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
    use crate::cms::tests::throwaway;

    fn manifest_path(p: &PackagePath) -> std::path::PathBuf {
        p.release_detection()
            .join(adtwrap_workspace::index::MANIFEST)
    }

    /// These packages have no release to make again; the last test compares a real one.
    fn approve(company: &Company, dir: &Path, note: &str, env: &Env) -> Result<Approval> {
        approve_as(company, dir, note, env, Signer::mine)
    }

    fn approve_as(
        company: &Company,
        dir: &Path,
        note: &str,
        env: &Env,
        signer: impl FnOnce(&[&str]) -> Result<Option<Signer>>,
    ) -> Result<Approval> {
        approve_with(
            company,
            dir,
            note,
            Shown::default(),
            env,
            |_, _, _| Ok(()),
            signer,
        )
    }

    fn check_publish(company: &Company, p: &PackagePath) -> Result<()> {
        super::check_publish(company, p, &BuiltManifest::read(p)?)
    }

    /// Lists `name` with the certificate of `signer`.
    fn list(company: &mut Company, name: &str, signer: &Signer) {
        *company = crate::reviewers::add(company, name, &format!("TEST\\{name}"), &signer.sha256())
            .unwrap();
        company.config.require_approval = Some(true);
    }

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

    /// A real build: only one that is what the project gives is signed, also when the release
    /// and its manifest agree, and only the build and project that were shown.
    #[test]
    fn a_release_that_is_not_the_projects_is_not_signed() {
        use adtwrap_workspace::settings::PsadtSource;
        if adtwrap_psadt::local_module_versions()
            .iter()
            .all(|v| v != "4.1.8")
        {
            eprintln!("PSAppDeployToolkit 4.1.8 is not installed; the test is skipped");
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let mut company = Company::init("Contoso", &tmp.path().join("Contoso")).unwrap();
        company.config.psadt_version = Some("4.1.8".into());
        company.config.features.intune = Some(false);
        company.config.features.sccm = Some(false);
        company.config.features.workspaceone = Some(true);
        company.save().unwrap();
        let signer = throwaway(-1, 30);
        list(&mut company, "B. Reviewer", &signer);
        let mut settings = Settings::default();
        settings.paths.psadt_cache = Some(tmp.path().join("cache"));
        settings.psadt.source = PsadtSource::LocalModule;
        let mut packager = env("A. Selle");
        packager.account = r"TEST\A. Selle".into();
        // Another day than the build's: the script says when it was built.
        let mut reviewer = env("B. Reviewer");
        reviewer.account = r"TEST\B. Reviewer".into();
        reviewer.date = "2026-11-21".into();
        let made = crate::new_package(
            &company,
            &crate::NewRequest {
                installer: Some(
                    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/7z2409-x64.msi"),
                ),
                ..Default::default()
            },
            &packager,
        )
        .unwrap();
        let dir = made.project_dir;
        let package = package_of(&company, &dir).unwrap();
        let build = || {
            crate::build(
                &settings,
                &company,
                &dir,
                &crate::BuildOptions::default(),
                &packager,
                &mut |_| {},
            )
            .unwrap();
        };
        build();
        let compare = || {
            let pd = ProjectDir::open(&dir).unwrap();
            let m = BuiltManifest::read(&package).unwrap();
            crate::review::compare(
                &settings,
                &company,
                &pd,
                &package,
                &m,
                &reviewer,
                crate::review::For::Approval,
            )
            .map_err(|e| e.to_string())
        };
        compare().unwrap();

        // Files changed, added and removed, with the manifest made to agree.
        let release = package.release_psadt();
        let path = manifest_path(&package);
        let good = std::fs::read_to_string(&path).unwrap();
        let forge = |change: &dyn Fn(&mut Vec<serde_json::Value>)| {
            let mut m: serde_json::Value = serde_json::from_str(&good).unwrap();
            change(m["files"].as_array_mut().unwrap());
            std::fs::write(&path, m.to_string()).unwrap();
        };
        let script = release.join("Invoke-AppDeployToolkit.ps1");
        let text = std::fs::read_to_string(&script).unwrap();
        std::fs::write(&script, format!("{text}\r\ncalc.exe\r\n")).unwrap();
        let sha = adtwrap_inspect::sha256_file(&script).unwrap();
        forge(&|files| {
            let f = files
                .iter_mut()
                .find(|f| f["path"] == "Invoke-AppDeployToolkit.ps1")
                .unwrap();
            f["sha256"] = sha.clone().into();
        });
        let err = compare().unwrap_err();
        assert!(
            err.contains("changed: Invoke-AppDeployToolkit.ps1"),
            "{err}"
        );
        // Nor is it run on this computer: a test there stops before its steps (none here).
        let opts = serde_json::from_value(serde_json::json!({ "place": "local", "steps": [] }));
        let err = crate::test::test(
            &settings,
            &company,
            &dir,
            &opts.unwrap(),
            &reviewer,
            &std::sync::atomic::AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("is not run on this computer") && err.contains("changed: Invoke-App"),
            "{err}"
        );
        // The whole approval says the same, and leaves nothing.
        let err = super::approve(&settings, &company, &dir, "", Shown::default(), &reviewer)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("changed: Invoke-AppDeployToolkit.ps1"),
            "{err}"
        );
        assert!(adtwrap_workspace::approval::read_signature(&package).is_none());
        // Only a signature block after it: what a company that signs its scripts has.
        std::fs::write(
            &script,
            format!("{text}\r\n# SIG # Begin signature block\r\n# AAAA\r\n# SIG # End signature block\r\n"),
        )
        .unwrap();
        let sha = adtwrap_inspect::sha256_file(&script).unwrap();
        forge(&|files| {
            let f = files
                .iter_mut()
                .find(|f| f["path"] == "Invoke-AppDeployToolkit.ps1")
                .unwrap();
            f["sha256"] = sha.clone().into();
        });
        compare().unwrap();
        std::fs::write(&script, &text).unwrap();

        forge(&|files| {
            files.push(serde_json::json!({ "path": "version.dll", "size": 1, "sha256": "ab" }))
        });
        let err = compare().unwrap_err();
        assert!(err.contains("not from the project: version.dll"), "{err}");
        forge(&|files| files.retain(|f| f["path"] != r"Files\7z2409-x64.msi"));
        let err = compare().unwrap_err();
        assert!(err.contains("missing: Files"), "{err}");
        // What is rendered into the script is not taken from the manifest as it is.
        for (key, value, why) in [
            ("generator", "adtwrap 0.0.1", "built with adtwrap 0.0.1"),
            ("built", "2026-11-19\r\ncalc", "when it was made"),
        ] {
            let mut m: serde_json::Value = serde_json::from_str(&good).unwrap();
            m[key] = value.into();
            std::fs::write(&path, m.to_string()).unwrap();
            let err = compare().unwrap_err();
            assert!(err.contains(why), "{err}");
        }
        std::fs::write(&path, &good).unwrap();

        // An installer changed in the project after the build is not what was built.
        let installer = dir.join("Files").join("7z2409-x64.msi");
        let msi = std::fs::read(&installer).unwrap();
        std::fs::write(&installer, "other").unwrap();
        let err = compare().unwrap_err();
        assert!(err.contains(r"changed: Files\7z2409-x64.msi"), "{err}");
        std::fs::write(&installer, msi).unwrap();

        // The build that was shown is signed and published; a change after that is not.
        let shown = about(&company, &dir).unwrap();
        assert_eq!(shown.lines, ["Built with PSAppDeployToolkit 4.1.8"]);
        let project = ProjectDir::open(&dir).unwrap().project;
        approve_with(
            &company,
            &dir,
            "",
            Shown {
                manifest_sha256: Some(&shown.manifest_sha256),
                project: Some(&project),
            },
            &reviewer,
            |pd, package, m| {
                crate::review::compare(
                    &settings,
                    &company,
                    pd,
                    package,
                    m,
                    &reviewer,
                    crate::review::For::Approval,
                )
            },
            |_| Ok(Some(signer)),
        )
        .unwrap();
        let upload = || {
            let mine = tempfile::tempdir().unwrap();
            crate::publish::ws1_upload_to(&settings, &company, &dir, &packager, mine.path())
                .map(|_| ())
                .map_err(|e| e.to_string())
        };
        upload().unwrap();
        std::fs::write(&script, format!("{text}\r\ncalc.exe\r\n")).unwrap();
        assert!(upload().is_err());
        std::fs::write(&script, &text).unwrap();
        upload().unwrap();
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
        assert!(
            report_line(&company, &p).starts_with("Approved by A on 2026-11-19 10:00: looks good.")
        );

        // A new build is not approved.
        build(&p, "A", "2026-11-19T11:00:00+01:00");
        assert!(matches!(
            state(&company, &dir).unwrap(),
            State::Stale { .. }
        ));
        assert!(report_line(&company, &p).starts_with("Not approved: A approved an earlier build"));
    }

    #[test]
    fn the_company_can_require_four_eyes() {
        let (_tmp, mut company, p) = setup();
        company.config.require_approval = Some(true);
        let dir = p.project();
        build(&p, "A. Selle", "2026-11-19T09:00:00+01:00");
        // Without a list nobody's approval counts, and the message says what to do.
        for err in [
            check_publish(&company, &p).unwrap_err(),
            approve(&company, &dir, "", &env("B. Reviewer")).unwrap_err(),
        ] {
            assert!(err.to_string().contains("lists no reviewers"), "{err}");
        }
        let signer = throwaway(-1, 30);
        list(&mut company, "B. Reviewer", &signer);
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
        // Not on the list; on it, but with the certificate on another computer.
        let err = approve(&company, &dir, "", &env("C"))
            .unwrap_err()
            .to_string();
        assert!(err.contains("not one of the company's reviewers"), "{err}");
        let err = approve(&company, &dir, "", &env("B. Reviewer"))
            .unwrap_err()
            .to_string();
        assert!(err.contains("not on this computer"), "{err}");
        assert!(check_publish(&company, &p).is_err());
        // Not what was shown, or not what the project gives: nothing is signed.
        let other = Shown {
            manifest_sha256: Some("ab"),
            project: None,
        };
        let mut edited = as_built.clone();
        edited.app.name = "Other".into();
        let changed = Shown {
            manifest_sha256: None,
            project: Some(&edited),
        };
        for (shown, differs, why) in [
            (other, false, "built again since"),
            (changed, false, "is not the project shown"),
            (Shown::default(), true, "differs"),
        ] {
            let err = approve_with(
                &company,
                &dir,
                "",
                shown,
                &env("B. Reviewer"),
                |_, _, _| {
                    if differs {
                        Err(Error::Other("differs".into()))
                    } else {
                        Ok(())
                    }
                },
                |_| panic!("asked for a certificate"),
            )
            .unwrap_err()
            .to_string();
            assert!(err.contains(why), "{why}: {err}");
        }
        approve_as(&company, &dir, "", &env("B. Reviewer"), |_| {
            Ok(Some(signer))
        })
        .unwrap();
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

    /// What someone who can write in the package folder, but not in `.adtwrap`, may try.
    #[test]
    fn an_approval_cannot_be_forged() {
        use adtwrap_workspace::approval::{read_bytes, read_signature, to_bytes, write_signed};
        let (_tmp, mut company, p) = setup();
        let (reviewer, other) = (throwaway(-1, 30), throwaway(-1, 30));
        list(&mut company, "B. Reviewer", &reviewer);
        let dir = p.project();
        build(&p, "A. Selle", "2026-11-19T09:00:00+01:00");
        let refused = |company: &Company, why: &str| {
            let err = check_publish(company, &p).unwrap_err().to_string();
            assert!(err.contains(why), "{why}: {err}");
            assert!(!matches!(state_of(company, &p), State::Approved { .. }));
            assert!(report_line(company, &p).starts_with("Not approved"));
        };

        // Written by hand with the right hash, or given before the rule: not signed.
        let forged = Approval {
            by: "B. Reviewer".into(),
            account: r"TEST\B. Reviewer".into(),
            manifest_sha256: BuiltManifest::read(&p).unwrap().sha256(),
            built_account: r"TEST\A. Selle".into(),
            format: FORMAT.into(),
            company_id: company.config.company_id.clone().unwrap(),
            package: package_id(&p),
            ..Default::default()
        };
        adtwrap_workspace::approval::write(&p, &forged).unwrap();
        refused(&company, "not signed");
        // Signed with a certificate of the packager's own.
        let bytes = to_bytes(&forged);
        write_signed(&p, &bytes, Some(&other.sign(&bytes).unwrap())).unwrap();
        refused(&company, "not in the company's list");

        // The reviewer's own, signed for something else.
        let signed_for = |change: &dyn Fn(&mut Approval)| {
            let mut a = forged.clone();
            change(&mut a);
            let bytes = to_bytes(&a);
            write_signed(&p, &bytes, Some(&reviewer.sign(&bytes).unwrap())).unwrap();
        };
        signed_for(&|a| a.package = r"V\App\2.0".into());
        refused(&company, "another package or company");
        signed_for(&|a| a.company_id = "another".into());
        refused(&company, "another package or company");
        signed_for(&|a| a.format = String::new());
        refused(&company, "another package or company");

        // One that counts, whatever name the file gives: the list's name is shown.
        signed_for(&|a| a.by = "Someone".into());
        check_publish(&company, &p).unwrap();
        assert!(
            matches!(state_of(&company, &p), State::Approved { approval } if approval.by == "B. Reviewer")
        );
        // The same signature over other words.
        let sig = read_signature(&p).unwrap();
        let mut a = read_bytes(&p).unwrap().0;
        a.note = "Changed".into();
        write_signed(&p, &to_bytes(&a), Some(&sig)).unwrap();
        refused(&company, "changed after it was signed");

        // Taken off the list, the reviewer's approvals no longer count.
        signed_for(&|_| {});
        check_publish(&company, &p).unwrap();
        let mut without = company.clone();
        without.config.reviewers[0].certificate_sha256 = other.sha256();
        refused(&without, "not in the company's list");
        without.config.reviewers.clear();
        refused(&without, "lists no reviewers");

        // The manifest swapped for another: it was not what was approved.
        build(&p, "A. Selle", "2026-11-19T11:00:00+01:00");
        refused(&company, "approved an earlier build");

        // A reviewer's own build, also when the approval is made by hand.
        build(&p, "B. Reviewer", "2026-11-19T12:00:00+01:00");
        let own = BuiltManifest::read(&p).unwrap().sha256();
        signed_for(&|a| a.manifest_sha256.clone_from(&own));
        refused(&company, "built this package too");
        assert!(
            approve(&company, &dir, "", &env("B. Reviewer"))
                .unwrap_err()
                .to_string()
                .contains("someone else")
        );
    }

    #[test]
    fn a_certificate_out_of_date_does_not_count() {
        let (_tmp, mut company, p) = setup();
        let (good, old) = (throwaway(-1, 30), throwaway(-30, -1));
        list(&mut company, "C. Reviewer", &good);
        list(&mut company, "B. Reviewer", &old);
        build(&p, "A. Selle", "2026-11-19T09:00:00+01:00");
        approve_as(&company, &p.project(), "", &env("C. Reviewer"), |_| {
            Ok(Some(good))
        })
        .unwrap();
        let err = approve_as(&company, &p.project(), "", &env("B. Reviewer"), |_| {
            Ok(Some(old))
        })
        .unwrap_err()
        .to_string();
        assert!(err.contains("not in date"), "{err}");
        // The colleague's approval is still there.
        check_publish(&company, &p).unwrap();
    }
}
