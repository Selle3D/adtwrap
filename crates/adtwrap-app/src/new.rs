//! New packages, imported installers and new versions.

use std::path::{Path, PathBuf};

use adtwrap_core::ProjectDir;
use adtwrap_inspect::{InstallerInfo, Provenance};
use adtwrap_types::{Arch, Project};
use adtwrap_workspace::index::{self, Index};
use adtwrap_workspace::{Company, PackagePath};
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
    if let Some(lang) = &req.lang {
        project.app.lang = lang.clone();
    }
    if let Some(arch) = req.arch {
        if arch != project.app.arch {
            provenance.remove("app.arch");
        }
        project.app.arch = arch;
    }
    project.app.author = Some(env.user.clone());
    project.template = req
        .template
        .clone()
        .or_else(|| company.config.default_template.clone());

    for (field, value) in [
        ("vendor", &project.app.vendor),
        ("name", &project.app.name),
        ("version", &project.app.version),
    ] {
        if value.trim().is_empty() {
            return Err(Error::Other(format!(
                "the {field} is required; the installer did not supply one"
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
        std::fs::copy(src, &dest).map_err(io(&dest))?;
        if let Some(png) = &info.icon_png {
            let icon = pd.assets_dir().join("AppIcon.png");
            std::fs::write(&icon, png).map_err(io(&icon))?;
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
    std::fs::copy(installer, &dest).map_err(io(&dest))?;
    changes.push(format!("copied {} into Files", info.file_name));
    p.source = s.source.clone();
    changes.push("recorded the installer in [source]".into());

    for kind in adtwrap_types::DeploymentKind::ALL {
        if p.actions(kind).is_empty() && !s.actions(kind).is_empty() {
            *p.actions_mut(kind) = s.actions(kind).to_vec();
            changes.push(format!("added {} steps from the installer", kind.key()));
        }
    }
    if p.detection.is_empty() && !s.detection.is_empty() {
        p.detection = s.detection;
        changes.push("added detection rules from the installer".into());
    }
    if p.behaviour.processes_to_close.is_empty() && !s.behaviour.processes_to_close.is_empty() {
        p.behaviour.processes_to_close = s.behaviour.processes_to_close;
        changes.push("added processes to close".into());
    }
    if p.app.icon.is_none()
        && let Some(png) = &info.icon_png
    {
        let icon = pd.root.join(adtwrap_core::ASSETS_DIR).join("AppIcon.png");
        std::fs::create_dir_all(icon.parent().expect("has a parent")).map_err(io(&icon))?;
        std::fs::write(&icon, png).map_err(io(&icon))?;
        p.app.icon = Some("Assets/AppIcon.png".into());
        changes.push("saved the application icon".into());
    }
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
        std::fs::copy(i, &dest).map_err(io(&dest))?;
        let old = ProjectDir::open(project_dir)?.project.source;
        let mut pd = ProjectDir::open(&next.project())?;
        let new = adtwrap_inspect::suggest(&info).project.source;
        let moved = match (&old, &new) {
            (Some(o), Some(n)) => retarget(&mut pd.project, o, n),
            _ => 0,
        };
        pd.project.source = new;
        pd.write_fresh()?;
        changes.push(format!("copied {} into Files", info.file_name));
        if moved > 0 {
            changes.push(format!(
                "{moved} reference(s) to the old installer or product code now point to the new one"
            ));
        }
        changes.push("check inline scripts for the old installer's name".into());
    }
    update_index(company, &next);
    Ok((next.project(), changes))
}

pub(crate) fn update_index(company: &Company, path: &PackagePath) {
    let mut idx = Index::load(&company.root)
        .unwrap_or_else(|| index::scan(&company.root).unwrap_or_default());
    idx.schema = 1;
    idx.upsert(index::entry_for(path));
    // The index is a cache; failing to write it never fails the operation.
    let _ = idx.save(&company.root);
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
    for rule in &mut p.detection {
        if let DetectionRule::Msi {
            product_code,
            version,
            ..
        } = rule
        {
            swap(product_code, &mut n);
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
