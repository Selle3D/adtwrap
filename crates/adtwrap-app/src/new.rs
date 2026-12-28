//! New packages, imported installers and new versions.

use std::path::{Path, PathBuf};

use adtwrap_core::ProjectDir;
use adtwrap_inspect::{InstallerInfo, Provenance};
use adtwrap_types::{Arch, InstallAs, Phase, Project};
use adtwrap_workspace::index::{self, Index};
use adtwrap_workspace::{Company, PackageDefaults, PackagePath};
use serde::Serialize;

use crate::{Env, Error, Result, io};

/// What the packager typed; anything left `None` is taken from the installer.
#[derive(Debug, Clone, Default)]
pub struct NewRequest {
    pub installer: Option<PathBuf>,
    pub vendor: Option<String>,
    pub name: Option<String>,
    pub version: Option<String>,
    pub arch: Option<Arch>,
    pub lang: Option<String>,
    pub template: Option<String>,
    /// Who it installs for, when the packager chose; it wins over the installer's guess and
    /// the defaults. A user install runs without administrator rights.
    pub install_as: Option<InstallAs>,
    /// The packager's own defaults (`settings.toml`); the company's and the template's win
    /// over them.
    pub personal: PackageDefaults,
}

#[derive(Debug, Clone, Serialize)]
pub struct NewPackage {
    pub project_dir: PathBuf,
    pub vendor: String,
    pub app: String,
    pub version: String,
    /// Where each value came from, for fields the installer supplied.
    pub provenance: Provenance,
    /// Notes from the inspection the packager should read.
    pub notes: Vec<String>,
    pub installer: Option<InstallerInfo>,
}

/// Creates `<company>\<Vendor>\<App>\<Version>` from an installer and/or typed values.
pub fn new_package(company: &Company, req: &NewRequest, env: &Env) -> Result<NewPackage> {
    let info = match &req.installer {
        Some(path) => Some(adtwrap_inspect::inspect(path)?),
        None => None,
    };
    let (mut project, mut provenance) = match &info {
        Some(i) => {
            let p = adtwrap_inspect::suggest(i);
            (p.project, p.provenance)
        }
        None => (
            Project::new(adtwrap_types::App::new("", "", "")),
            Provenance::new(),
        ),
    };

    let mut typed = |field: &str, value: &Option<String>, target: &mut String| {
        if let Some(v) = value.as_ref().filter(|v| !v.trim().is_empty()) {
            if *target != *v {
                provenance.remove(field);
            }
            *target = v.trim().to_string();
        }
    };
    typed("app.vendor", &req.vendor, &mut project.app.vendor);
    typed("app.name", &req.name, &mut project.app.name);
    typed("app.version", &req.version, &mut project.app.version);
    project.app.author = Some(env.user.clone());
    // The company's defaults, then the packager's, where the installer said nothing.
    company
        .config
        .package_defaults
        .over(&req.personal)
        .apply(&mut project, |field| provenance.contains_key(field));
    // The template on top: the company's standard for a package, where the installer
    // said nothing.
    project.template = req
        .template
        .clone()
        .or_else(|| company.config.default_template.clone());
    if let Some(name) = company.template_name(project.template.as_deref()) {
        company
            .template(&name)?
            .settings
            .apply(&mut project, None, true, |field| {
                provenance.contains_key(field)
            });
    }
    if let Some(lang) = req.lang.as_ref().filter(|l| !l.trim().is_empty()) {
        project.app.lang = lang.trim().to_string();
    }
    if let Some(who) = req.install_as
        && who != project.deployment.install_as
    {
        provenance.remove("deployment.install_as");
        project.deployment.install_as = who;
        project.deployment.require_admin = who == InstallAs::System;
    }
    if let Some(arch) = req.arch {
        if arch != project.app.arch {
            provenance.remove("app.arch");
        }
        project.app.arch = arch;
    }
    if let Some(prefix) = company
        .config
        .active_setup_prefix
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty())
        && project.per_user.key.trim().is_empty()
    {
        project.per_user.key = format!(
            "{prefix}_{}_{}",
            project.app.vendor.trim(),
            project.app.name.trim()
        );
    }

    for (field, flag, value) in [
        ("vendor", "--vendor", &project.app.vendor),
        ("name", "--name", &project.app.name),
        ("version", "--app-version", &project.app.version),
    ] {
        if value.trim().is_empty() {
            return Err(Error::Other(format!(
                "the {field} is required and the installer does not say it; give it ({flag} on the command line)"
            )));
        }
    }

    let path = PackagePath::new(
        &company.root,
        &project.app.vendor,
        &project.app.name,
        &project.app.version,
    )?;
    let pd = path.create(project, adtwrap_gen::docs::NOTES_TEMPLATE)?;

    if let (Some(src), Some(info)) = (&req.installer, &info) {
        let dest = pd.files_dir().join(&info.file_name);
        let inside = path.inside();
        inside.copy_in(src, &dest).map_err(io(&dest))?;
        if let Some(png) = &info.icon_png {
            let icon = pd.assets_dir().join("AppIcon.png");
            inside.write(&icon, png).map_err(io(&icon))?;
        }
    }
    update_index(company, &path);

    Ok(NewPackage {
        project_dir: pd.root,
        vendor: path.vendor,
        app: path.app,
        version: path.version,
        provenance,
        notes: info.as_ref().map(|i| i.notes.clone()).unwrap_or_default(),
        installer: info,
    })
}

/// Whether the file a step names is one of the package's that is not in `files` (its `Files`
/// folder). A path to anywhere else, such as a server's, says nothing about the package's
/// files and is not looked at: Windows would sign in to that server.
fn missing_in(files: &Path, name: &str) -> bool {
    adtwrap_core::join_inside(files, name).is_some_and(|f| !f.is_file())
}

/// The folder of the project at `root` for writing, through no link: neither in it nor in
/// its place.
pub(crate) fn project_folder(root: &Path) -> adtwrap_core::Inside {
    adtwrap_core::Inside::new(root.parent().unwrap_or(root))
}

/// Reads an installer into an existing project: copies it into `Files`, records it, and
/// fills in what the project does not have yet. Steps and rules the packager wrote are
/// kept; the project file is rewritten from the model, so comments in it are lost.
pub fn import_installer(project_dir: &Path, installer: &Path) -> Result<Vec<String>> {
    let mut pd = ProjectDir::open(project_dir)?;
    let _lock = crate::hold(&pd.root, &Env::current())?;
    let info = adtwrap_inspect::inspect(installer)?;
    let proposal = adtwrap_inspect::suggest(&info);
    let mut changes = Vec::new();
    let p = &mut pd.project;
    let s = proposal.project;

    let dest = pd.root.join(adtwrap_core::FILES_DIR).join(&info.file_name);
    let inside = project_folder(&pd.root);
    inside.copy_in(installer, &dest).map_err(io(&dest))?;
    changes.push(format!("copied {} into Files", info.file_name));
    if let Some(note) = crate::attest::signer_change(
        p.source.as_ref().and_then(|x| x.signer.as_deref()),
        s.source.as_ref().and_then(|x| x.signer.as_deref()),
    ) {
        changes.push(note);
    }
    p.source = s.source.clone();
    changes.push("recorded the installer in [source]".into());

    for kind in adtwrap_types::DeploymentKind::ALL {
        if p.actions(kind).is_empty() && !s.actions(kind).is_empty() {
            *p.actions_mut(kind) = s.actions(kind).to_vec();
            changes.push(format!("added {} steps from the installer", kind.key()));
        }
    }
    // With variants each has its own rules: a package-wide rule for one installer would
    // have to match on every computer and fail where another variant applies.
    if !p.variants.is_empty() {
        changes.push(
            "left the detection rules alone: the package has variants, each with its own; use Import installer as variant for another one".into(),
        );
    } else if p.detection.is_empty() && !s.detection.is_empty() {
        p.detection = s.detection;
        changes.push("added detection rules from the installer".into());
    }
    if p.upgrade.is_empty() && !s.upgrade.is_empty() {
        p.upgrade = s.upgrade;
        changes.push("added the rules that remove earlier versions".into());
    }
    if p.behaviour.processes_to_close.is_empty() && !s.behaviour.processes_to_close.is_empty() {
        p.behaviour.processes_to_close = s.behaviour.processes_to_close;
        changes.push("added processes to close".into());
    }
    if p.app.icon.is_none()
        && let Some(png) = &info.icon_png
    {
        let icon = pd.root.join(adtwrap_core::ASSETS_DIR).join("AppIcon.png");
        inside
            .create_dir_all(icon.parent().expect("has a parent"))
            .and_then(|()| inside.write(&icon, png))
            .map_err(io(&icon))?;
        p.app.icon = Some("Assets/AppIcon.png".into());
        changes.push("saved the application icon".into());
    }
    pd.write_fresh()?;
    Ok(changes)
}

/// The architecture an installer says it is for.
fn variant_arch(arch: Option<&str>) -> Option<adtwrap_types::VariantArch> {
    use adtwrap_types::VariantArch;
    match arch?.to_ascii_lowercase().as_str() {
        "x64" | "amd64" => Some(VariantArch::X64),
        "x86" | "intel" => Some(VariantArch::X86),
        "arm64" => Some(VariantArch::Arm64),
        _ => None,
    }
}

/// A variant name not taken yet: `base`, else `base 2`, `base 3`, ...
fn free_name(p: &Project, base: &str) -> String {
    (1..)
        .map(|n| {
            if n == 1 {
                base.to_string()
            } else {
                format!("{base} {n}")
            }
        })
        .find(|n| p.variant(n).is_none())
        .expect("unbounded")
}

/// Reads one more installer into a package as a variant of its own: for another
/// architecture or language. It is copied into `Files`, its install, uninstall and repair
/// steps are added for the variant only, and its detection rules become the variant's.
/// The first time, the installer already in the package becomes a variant too, with the
/// steps and MSI rule that are its own.
pub fn import_variant(project_dir: &Path, installer: &Path) -> Result<Vec<String>> {
    use adtwrap_types::{DetectionRule, Variant};
    let mut pd = ProjectDir::open(project_dir)?;
    let _lock = crate::hold(&pd.root, &Env::current())?;
    let info = adtwrap_inspect::inspect(installer)?;
    let s = adtwrap_inspect::suggest(&info).project;
    let p = &mut pd.project;
    let mut changes = Vec::new();

    if p.source
        .as_ref()
        .is_some_and(|src| src.file.eq_ignore_ascii_case(&info.file_name))
    {
        return Err(Error::Other(format!(
            "{} is the package's installer already",
            info.file_name
        )));
    }
    let dest = pd.root.join(adtwrap_core::FILES_DIR).join(&info.file_name);
    let inside = project_folder(&pd.root);
    inside.copy_in(installer, &dest).map_err(io(&dest))?;
    changes.push(format!("copied {} into Files", info.file_name));
    changes.extend(crate::attest::signer_change(
        p.source.as_ref().and_then(|x| x.signer.as_deref()),
        s.source.as_ref().and_then(|x| x.signer.as_deref()),
    ));

    // The installer already there becomes a variant, with what is its own.
    if p.variants.is_empty()
        && let Some(src) = p.source.clone()
    {
        let arch = p.app.arch.as_str();
        let name = free_name(p, arch);
        let mut first = Variant {
            name: name.clone(),
            arch: variant_arch(Some(arch)),
            ..Default::default()
        };
        let own_file = |a: &adtwrap_types::Action| {
            a.params.values().any(|v| {
                v.as_str()
                    .is_some_and(|f| f.eq_ignore_ascii_case(&src.file))
            }) || src.product_code.as_deref().is_some_and(|code| {
                a.params
                    .values()
                    .any(|v| v.as_str().is_some_and(|f| f.eq_ignore_ascii_case(code)))
            })
        };
        let mut moved = 0;
        for kind in adtwrap_types::DeploymentKind::ALL {
            for a in p.actions_mut(kind).iter_mut() {
                if a.variant.is_none() && own_file(a) {
                    a.variant = Some(name.clone());
                    moved += 1;
                }
            }
        }
        if let Some(code) = src.product_code.as_deref() {
            let (own, rest): (Vec<_>, Vec<_>) = p.detection.drain(..).partition(|r| {
                matches!(r, DetectionRule::Msi { product_code, .. } if product_code.eq_ignore_ascii_case(code))
            });
            p.detection = rest;
            first.detection = own;
        }
        changes.push(format!(
            "made {} the variant `{name}`, with {moved} step(s) and {} detection rule(s) of its own",
            src.file,
            first.detection.len()
        ));
        p.variants.push(first);
    }

    // A new version of a package with variants: the variant for this architecture whose
    // installer is not here any more takes the new one, steps and rules.
    let files = pd.root.join(adtwrap_core::FILES_DIR);
    let arch = variant_arch(info.arch.as_deref());
    let stale = p.variants.iter().position(|v| {
        arch.is_some()
            && v.arch == arch
            && adtwrap_types::DeploymentKind::ALL.iter().any(|k| {
                p.actions(*k).iter().any(|a| {
                    a.variant
                        .as_deref()
                        .is_some_and(|n| n.trim().eq_ignore_ascii_case(v.name.trim()))
                        && a.params
                            .get("FilePath")
                            .and_then(|f| f.as_str())
                            .is_some_and(|f| missing_in(&files, f))
                })
            })
    });
    if let Some(i) = stale {
        let name = p.variants[i].name.trim().to_string();
        for kind in adtwrap_types::DeploymentKind::ALL {
            p.actions_mut(kind).retain(|a| {
                !(a.phase == Phase::Main
                    && a.variant
                        .as_deref()
                        .is_some_and(|n| n.trim().eq_ignore_ascii_case(&name)))
            });
            for mut a in s
                .actions(kind)
                .iter()
                .filter(|a| a.phase == Phase::Main)
                .cloned()
            {
                a.variant = Some(name.clone());
                p.actions_mut(kind).push(a);
            }
        }
        p.variants[i].detection = s.detection;
        changes.push(format!(
            "the variant `{name}` now installs {} with its steps and detection rules",
            info.file_name
        ));
        pd.write_fresh()?;
        return Ok(changes);
    }

    let base = info
        .arch
        .clone()
        .filter(|a| p.variant(a).is_none())
        .unwrap_or_else(|| {
            installer
                .file_stem()
                .map(|f| f.to_string_lossy().into_owned())
                .unwrap_or_else(|| "variant".into())
        });
    let name = free_name(p, &base);
    let mut added = 0;
    for kind in adtwrap_types::DeploymentKind::ALL {
        for mut a in s
            .actions(kind)
            .iter()
            .filter(|a| a.phase == Phase::Main)
            .cloned()
        {
            a.variant = Some(name.clone());
            p.actions_mut(kind).push(a);
            added += 1;
        }
    }
    p.variants.push(Variant {
        name: name.clone(),
        arch: variant_arch(info.arch.as_deref()),
        language: None,
        detection: s.detection,
    });
    changes.push(format!(
        "added the variant `{name}` with {added} step(s) for {}",
        info.file_name
    ));
    pd.write_fresh()?;
    Ok(changes)
}

/// Starts a new version of the package at `project_dir`, optionally reading the new
/// installer into it.
pub fn new_version(
    company: &Company,
    project_dir: &Path,
    version: &str,
    installer: Option<&Path>,
) -> Result<(PathBuf, Vec<String>)> {
    let previous = PackagePath::from_project_dir(&company.root, project_dir).ok_or_else(|| {
        Error::Other(format!(
            "{} is not inside {}",
            project_dir.display(),
            company.root.display()
        ))
    })?;
    let next = adtwrap_workspace::package::new_version_from(&previous, version)?;
    let mut changes = vec![format!(
        "created {} from {}",
        next.dir().display(),
        previous.version
    )];
    if let Some(i) = installer {
        // The steps of the previous version stay; the record, the media and whatever named
        // the old installer or its product code move to the new one.
        let info = adtwrap_inspect::inspect(i)?;
        let dest = next
            .project()
            .join(adtwrap_core::FILES_DIR)
            .join(&info.file_name);
        next.inside().copy_in(i, &dest).map_err(io(&dest))?;
        let old = ProjectDir::open(project_dir)?.project.source;
        let mut pd = ProjectDir::open(&next.project())?;
        let proposal = adtwrap_inspect::suggest(&info).project;
        // An installer for another architecture: the package is for that one now.
        if info.arch.is_some() && proposal.app.arch != pd.project.app.arch {
            changes.push(format!(
                "the architecture is now {}, the new installer's (it was {})",
                proposal.app.arch.as_str(),
                pd.project.app.arch.as_str()
            ));
            pd.project.app.arch = proposal.app.arch;
        }
        let new = proposal.source;
        let signer = crate::attest::signer_change(
            old.as_ref().and_then(|x| x.signer.as_deref()),
            new.as_ref().and_then(|x| x.signer.as_deref()),
        );
        let moved = match (&old, &new) {
            (Some(o), Some(n)) => retarget(&mut pd.project, o, n),
            _ => 0,
        };
        pd.project.source = new;
        pd.write_fresh()?;
        changes.push(format!("copied {} into Files", info.file_name));
        changes.extend(signer);
        if moved > 0 {
            changes.push(format!(
                "{moved} reference(s) to the old installer or product code now point to the new one"
            ));
        }
        changes.push("check inline scripts for the old installer's name".into());
    } else {
        changes.push(format!(
            "detection and the steps still name the {} installer; import the new installer or update them, or the old version will count as installed",
            previous.version
        ));
    }
    // A package with variants has an installer per variant; only one is new here.
    if let Ok(pd) = ProjectDir::open(&next.project()) {
        let files = pd.files_dir();
        for v in &pd.project.variants {
            let missing: Vec<String> = adtwrap_types::DeploymentKind::ALL
                .iter()
                .flat_map(|k| pd.project.actions(*k).iter())
                .filter(|a| {
                    a.variant
                        .as_deref()
                        .is_some_and(|n| n.trim().eq_ignore_ascii_case(v.name.trim()))
                })
                .filter_map(|a| a.params.get("FilePath").and_then(|f| f.as_str()))
                .filter(|f| missing_in(&files, f))
                .map(str::to_string)
                .collect();
            if let Some(f) = missing.first() {
                changes.push(format!(
                    "the variant {} still names {f}, which is not in this version; add its new installer with Import installer as variant, or point its steps at it",
                    v.name.trim()
                ));
            }
        }
    }
    update_index(company, &next);
    Ok((next.project(), changes))
}

pub(crate) fn update_index(company: &Company, path: &PackagePath) {
    update_index_at(&company.root, path);
}

/// Brings the index's line for the package `path` up to date. The window shows the index
/// without reading the packages again, so whatever changes what it says about a package (a
/// build, a test, a publication) ends here.
pub(crate) fn update_index_at(root: &Path, path: &PackagePath) {
    // In the company's turn: two builds ending at the same moment each add their line to
    // the index the other has written, not to the one both read before.
    let _turn = adtwrap_workspace::lock::company(root);
    let mut idx = Index::load(root).unwrap_or_else(|| index::scan(root).unwrap_or_default());
    idx.schema = 1;
    idx.upsert(index::entry_for(path));
    // The index is a cache; failing to write it never fails the operation.
    let _ = idx.save(root);
}

/// Points steps and MSI detection rules that name the old installer, its product code or
/// its version at the new ones. Returns how many values changed.
fn retarget(
    p: &mut Project,
    old: &adtwrap_types::SourceInfo,
    new: &adtwrap_types::SourceInfo,
) -> usize {
    use adtwrap_types::{DetectionRule, ParamValue};

    let mut pairs: Vec<(String, String)> = Vec::new();
    if !old.file.is_empty() && !new.file.is_empty() && old.file != new.file {
        pairs.push((old.file.clone(), new.file.clone()));
    }
    if let (Some(o), Some(n)) = (&old.product_code, &new.product_code)
        && o != n
    {
        pairs.push((o.clone(), n.clone()));
    }
    let swap = |s: &mut String, n: &mut usize| {
        if let Some((_, to)) = pairs.iter().find(|(from, _)| from.eq_ignore_ascii_case(s)) {
            *s = to.clone();
            *n += 1;
        }
    };
    fn walk(v: &mut ParamValue, f: &mut dyn FnMut(&mut String)) {
        match v {
            ParamValue::String(s) => f(s),
            ParamValue::Array(items) => items.iter_mut().for_each(|i| walk(i, f)),
            _ => {}
        }
    }
    let mut n = 0;
    for kind in adtwrap_types::DeploymentKind::ALL {
        for a in p.actions_mut(kind) {
            for v in a.params.values_mut() {
                walk(v, &mut |s| swap(s, &mut n));
            }
        }
    }
    // A package with variants keeps each installer's rule in its variant. Only a rule that
    // names the old installer's product code is its own: variants share a version.
    let rules = p.detection.iter_mut().map(|r| (r, true)).chain(
        p.variants
            .iter_mut()
            .flat_map(|v| v.detection.iter_mut().map(|r| (r, false))),
    );
    for (rule, shared) in rules {
        if let DetectionRule::Msi {
            product_code,
            version,
            ..
        } = rule
        {
            let own = old
                .product_code
                .as_deref()
                .is_some_and(|c| c.eq_ignore_ascii_case(product_code));
            swap(product_code, &mut n);
            if !shared && !own {
                continue;
            }
            if let (Some(v), Some(ov), Some(nv)) =
                (version.as_mut(), &old.product_version, &new.product_version)
                && v == ov
            {
                *v = nv.clone();
                n += 1;
            }
        }
    }
    n
}

#[cfg(test)]
mod defaults_tests {
    use super::*;
    use adtwrap_types::DeployMode;

    #[test]
    fn a_new_package_starts_from_the_company_then_the_packager() {
        let tmp = tempfile::tempdir().unwrap();
        let mut company = Company::init("Contoso", &tmp.path().join("Contoso")).unwrap();
        company.config.active_setup_prefix = Some("Contoso".into());
        company.config.package_defaults = PackageDefaults {
            deploy_mode: Some(DeployMode::Silent),
            categories: Some(vec!["Utilities".into()]),
            ..Default::default()
        };
        let personal = PackageDefaults {
            deploy_mode: Some(DeployMode::Interactive),
            install_as: Some(InstallAs::User),
            require_admin: Some(false),
            author: Some("Packaging team".into()),
            lang: Some("SV".into()),
            ..Default::default()
        };
        let req = NewRequest {
            vendor: Some("Igor Pavlov".into()),
            name: Some("7-Zip".into()),
            version: Some("24.09".into()),
            personal,
            ..Default::default()
        };
        let made = new_package(&company, &req, &Env::fixed("A. Selle", "2026-10-24")).unwrap();
        let p = ProjectDir::open(&made.project_dir).unwrap().project;
        assert_eq!(p.deployment.deploy_mode, DeployMode::Silent);
        assert_eq!(p.deployment.install_as, InstallAs::User);
        assert!(!p.deployment.require_admin);
        assert_eq!(p.app.author.as_deref(), Some("Packaging team"));
        assert_eq!(p.app.lang, "SV");
        assert_eq!(p.portal.categories, ["Utilities"]);
        assert_eq!(p.per_user.key_for(&p.app), "Contoso_Igor_Pavlov_7-Zip");

        // A language typed in the dialog wins over every default.
        let req = NewRequest {
            version: Some("25.01".into()),
            lang: Some("DE".into()),
            ..req
        };
        let made = new_package(&company, &req, &Env::fixed("A. Selle", "2026-10-24")).unwrap();
        let p = ProjectDir::open(&made.project_dir).unwrap().project;
        assert_eq!(p.app.lang, "DE");

        // So does the choice of who it installs for.
        let req = NewRequest {
            version: Some("25.02".into()),
            install_as: Some(InstallAs::System),
            ..req
        };
        let made = new_package(&company, &req, &Env::fixed("A. Selle", "2026-10-24")).unwrap();
        let p = ProjectDir::open(&made.project_dir).unwrap().project;
        assert_eq!(p.deployment.install_as, InstallAs::System);
        assert!(p.deployment.require_admin);
    }

    #[test]
    fn a_new_package_takes_the_default_template() {
        let tmp = tempfile::tempdir().unwrap();
        let mut company = Company::init("Contoso", &tmp.path().join("Contoso")).unwrap();
        // The company's old defaults sit under the template.
        company.config.package_defaults.deploy_mode = Some(DeployMode::Interactive);
        company.config.package_defaults.defer_times = Some(1);
        let mut t = adtwrap_types::TemplateSettings {
            active_setup_prefix: Some("Contoso".into()),
            install: vec![adtwrap_types::Action {
                phase: adtwrap_types::Phase::Pre,
                command: Some("Write-ADTLogEntry".into()),
                ..Default::default()
            }],
            ..Default::default()
        };
        t.deployment.deploy_mode = Some(DeployMode::Silent);
        company.create_template("standard", None, &t).unwrap();
        company.config.default_template = Some("standard".into());
        let req = NewRequest {
            vendor: Some("Igor Pavlov".into()),
            name: Some("7-Zip".into()),
            version: Some("24.09".into()),
            ..Default::default()
        };
        let made = new_package(&company, &req, &Env::fixed("A. Selle", "2026-10-24")).unwrap();
        let p = ProjectDir::open(&made.project_dir).unwrap().project;
        assert_eq!(p.template.as_deref(), Some("standard"));
        assert_eq!(p.deployment.deploy_mode, DeployMode::Silent);
        assert_eq!(p.behaviour.defer_times, 1);
        assert_eq!(p.install[0].command.as_deref(), Some("Write-ADTLogEntry"));
        assert_eq!(p.per_user.key_for(&p.app), "Contoso_Igor_Pavlov_7-Zip");

        // A template that is not there stops it, rather than building something else.
        let req = NewRequest {
            version: Some("25.01".into()),
            template: Some("gone".into()),
            ..req
        };
        assert!(new_package(&company, &req, &Env::fixed("A. Selle", "2026-10-24")).is_err());
    }
}

#[cfg(test)]
mod retarget_tests {
    use super::*;
    use adtwrap_types::{Action, App, DetectionRule, Phase, SourceInfo, VersionOp};

    #[test]
    fn steps_and_detection_follow_the_new_installer() {
        let mut p = Project::new(App::new("Igor Pavlov", "7-Zip", "24.09"));
        p.install.push(
            Action::command(Phase::Main, "Start-ADTMsiProcess", "i")
                .with("Action", "Install")
                .with("FilePath", "7z2409-x64.msi"),
        );
        p.uninstall.push(
            Action::command(Phase::Main, "Start-ADTMsiProcess", "u")
                .with("Action", "Uninstall")
                .with("ProductCode", "{23170F69-40C1-2702-2409-000001000000}"),
        );
        p.detection.push(DetectionRule::Msi {
            product_code: "{23170F69-40C1-2702-2409-000001000000}".into(),
            version: Some("24.09.00.0".into()),
            op: VersionOp::GreaterThanOrEqual,
        });
        let old = SourceInfo {
            file: "7z2409-x64.msi".into(),
            product_code: Some("{23170F69-40C1-2702-2409-000001000000}".into()),
            product_version: Some("24.09.00.0".into()),
            ..Default::default()
        };
        let new = SourceInfo {
            file: "7z2501-x64.msi".into(),
            product_code: Some("{23170F69-40C1-2702-2501-000001000000}".into()),
            product_version: Some("25.01.00.0".into()),
            ..Default::default()
        };
        assert_eq!(retarget(&mut p, &old, &new), 4);
        assert_eq!(
            p.install[0].params["FilePath"].as_str(),
            Some("7z2501-x64.msi")
        );
        assert_eq!(
            p.uninstall[0].params["ProductCode"].as_str(),
            Some("{23170F69-40C1-2702-2501-000001000000}")
        );
        assert!(matches!(
            &p.detection[0],
            DetectionRule::Msi { product_code, version: Some(v), .. }
                if product_code.contains("2501") && v == "25.01.00.0"
        ));
    }
}

#[cfg(test)]
mod variant_tests {
    use super::*;
    use adtwrap_types::DetectionRule;

    #[test]
    fn a_second_installer_becomes_a_variant_and_the_first_one_too() {
        let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata");
        let tmp = tempfile::tempdir().unwrap();
        let company = Company::init("Contoso", &tmp.path().join("Contoso")).unwrap();
        let req = NewRequest {
            installer: Some(data.join("7z2409-x64.msi")),
            ..Default::default()
        };
        let made = new_package(&company, &req, &Env::fixed("A. Selle", "2026-10-24")).unwrap();
        // Only the 7-Zip MSI is in the repository: a copy under another name stands in for
        // a second installer.
        let second = tmp.path().join("7z2409-other.msi");
        std::fs::copy(data.join("7z2409-x64.msi"), &second).unwrap();
        let changes = import_variant(&made.project_dir, &second).unwrap();
        let p = ProjectDir::open(&made.project_dir).unwrap().project;
        assert_eq!(p.variants.len(), 2, "{changes:#?}");
        let (first, second) = (&p.variants[0], &p.variants[1]);
        assert_eq!(first.name, "x64");
        // Both are x64 here, so the second is named after its file.
        assert_eq!(second.name, "7z2409-other");
        assert_eq!(first.detection.len(), 1);
        assert_eq!(second.detection.len(), 1);
        assert!(p.detection.is_empty());
        let of = |n: &str| {
            p.install
                .iter()
                .filter(|a| a.variant.as_deref() == Some(n))
                .count()
        };
        assert!(of("x64") >= 1 && of("7z2409-other") >= 1);
        assert!(
            made.project_dir
                .join("Files")
                .join("7z2409-other.msi")
                .exists()
        );
        // The same file twice is refused.
        assert!(import_variant(&made.project_dir, &data.join("7z2409-x64.msi")).is_err());

        // The new installer of the first variant takes over that variant's rule only.
        let mut p = ProjectDir::open(&made.project_dir).unwrap().project;
        let (old, mut new) = (p.source.clone().unwrap(), p.source.clone().unwrap());
        new.product_code = Some("{11111111-2222-3333-4444-555555555555}".into());
        new.product_version = Some("25.01.00.0".into());
        // Two real installers share a version, never a product code.
        let DetectionRule::Msi { product_code, .. } = &mut p.variants[1].detection[0] else {
            panic!("an MSI rule");
        };
        *product_code = "{99999999-2222-3333-4444-555555555555}".into();
        let other = p.variants[1].detection.clone();
        retarget(&mut p, &old, &new);
        assert!(
            matches!(
                &p.variants[0].detection[0],
                DetectionRule::Msi { product_code, version: Some(v), .. }
                    if product_code.contains("1111") && v == "25.01.00.0"
            ),
            "{:?}",
            p.variants[0].detection
        );
        assert_eq!(p.variants[1].detection, other);

        // A new version brings no installers; the note says which variant lacks one, and
        // the next installer for its architecture takes that variant over.
        let (next, notes) = new_version(&company, &made.project_dir, "24.10", None).unwrap();
        assert!(
            notes
                .iter()
                .any(|n| n.contains("the variant x64 still names")),
            "{notes:#?}"
        );
        let newer = tmp.path().join("7z2410-x64.msi");
        std::fs::copy(data.join("7z2409-x64.msi"), &newer).unwrap();
        let changes = import_variant(&next, &newer).unwrap();
        assert!(
            changes
                .iter()
                .any(|c| c.contains("the variant `x64` now installs 7z2410-x64.msi")),
            "{changes:#?}"
        );
        let p = ProjectDir::open(&next).unwrap().project;
        assert_eq!(p.variants.len(), 2);
        assert!(p.install.iter().any(|a| a.variant.as_deref() == Some("x64")
            && a.params.get("FilePath").and_then(|f| f.as_str()) == Some("7z2410-x64.msi")));
        assert!(
            !p.install.iter().any(
                |a| a.params.get("FilePath").and_then(|f| f.as_str()) == Some("7z2409-x64.msi")
            )
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A path to a server in a step is not looked at: Windows would sign in there.
    #[test]
    fn only_the_packages_own_files_are_looked_for() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("there.msi"), "").unwrap();
        assert!(missing_in(tmp.path(), "gone.msi"));
        for name in [
            "there.msi",
            r"\\host\share\x.msi",
            "//host/share/x.msi",
            r"..\x.msi",
            r"C:\no\x.msi",
        ] {
            assert!(!missing_in(tmp.path(), name), "{name}");
        }
    }
}
