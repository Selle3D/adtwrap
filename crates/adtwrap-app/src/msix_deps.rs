//! What an MSIX needs on the computer: frameworks such as `Microsoft.UI.Xaml.2.8`. Windows
//! provisions an MSIX without them and reports no error, but no user can then start the app,
//! so they are installed in the same step (`-DependencyPackagePath`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::SystemTime;

use adtwrap_core::{FILES_DIR, ProjectDir};
use adtwrap_inspect::{InstallerInfo, MsixDependency, MsixIdentity};
use adtwrap_types::{Action, Diagnostic, PREREQUISITES_DIR, Project};

use crate::{Error, Result};

const PROVISION: &str = "Add-AppxProvisionedPackage";
const DEPENDENCY: &str = "-DependencyPackagePath ";

/// An MSIX the package carries, with its path in `Files`.
struct Carried {
    file: String,
    id: MsixIdentity,
}

/// The MSIX packages among `package_files`.
fn carried(root: &Path, package_files: &[String]) -> Vec<Carried> {
    let files = root.join(FILES_DIR);
    package_files
        .iter()
        .filter(|f| {
            let f = f.to_ascii_lowercase();
            [".msix", ".appx", ".msixbundle", ".appxbundle"]
                .iter()
                .any(|e| f.ends_with(e))
        })
        .filter_map(|f| {
            let path = adtwrap_core::join_inside(&files, f)?;
            Some(Carried {
                file: f.clone(),
                id: identity(&path)?,
            })
        })
        .collect()
}

/// Who the package at `path` is. Kept while the file is the same: the window validates at
/// every edit, and a bundle has a whole package to unpack.
fn identity(path: &Path) -> Option<MsixIdentity> {
    type Seen = HashMap<PathBuf, (u64, Option<SystemTime>, Option<MsixIdentity>)>;
    static SEEN: Mutex<Option<Seen>> = Mutex::new(None);
    let meta = std::fs::metadata(path).ok().filter(|m| m.is_file())?;
    let (size, changed) = (meta.len(), meta.modified().ok());
    let mut seen = SEEN.lock().unwrap_or_else(PoisonError::into_inner);
    let seen = seen.get_or_insert_default();
    if let Some((s, c, id)) = seen.get(path)
        && *s == size
        && *c == changed
    {
        return id.clone();
    }
    let id = adtwrap_inspect::msix_identity(path).ok();
    seen.insert(path.to_path_buf(), (size, changed, id.clone()));
    id
}

/// The install steps that provision an MSIX, with their script.
fn provisioning(project: &Project) -> impl Iterator<Item = (usize, &Action, &str)> {
    project.install.iter().enumerate().filter_map(|(i, a)| {
        let script = a.script.as_deref().filter(|s| s.contains(PROVISION))?;
        a.enabled.then_some((i, a, script))
    })
}

/// Whether `script` names the file at `path` in `Files`, outside comments.
fn names(script: &str, path: &str) -> bool {
    let file = path.rsplit('\\').next().unwrap_or(path);
    let quoted = adtwrap_gen::ps::quote(file).to_lowercase();
    let quoted = &quoted[1..quoted.len() - 1];
    script
        .lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .any(|l| {
            let l = l.to_lowercase();
            // `App.msix` is not named by `MyApp.msix`.
            l.match_indices(quoted).any(|(i, _)| {
                l[..i]
                    .chars()
                    .next_back()
                    .is_none_or(|c| matches!(c, '\'' | '"' | '\\' | '/' | ' '))
            })
        })
}

fn version(v: &str) -> [u64; 4] {
    let mut out = [0; 4];
    for (o, p) in out.iter_mut().zip(v.trim().split('.')) {
        *o = p.parse().unwrap_or(0);
    }
    out
}

/// Whether `have` is the package `need` asks for, new enough and for `app`'s Windows.
fn meets(have: &MsixIdentity, need: &MsixDependency, app: &MsixIdentity) -> bool {
    is_named(have, need)
        && version(&have.version) >= version(&need.min_version)
        && runs_with(have, app)
}

fn is_named(have: &MsixIdentity, need: &MsixDependency) -> bool {
    have.name.eq_ignore_ascii_case(&need.name)
        && (need.publisher.is_empty() || have.publisher == need.publisher)
}

fn runs_with(have: &MsixIdentity, app: &MsixIdentity) -> bool {
    let any = |a: &String| a == "neutral";
    app.architectures.iter().any(any)
        || have
            .architectures
            .iter()
            .any(|a| any(a) || app.architectures.contains(a))
}

fn wanted(d: &MsixDependency) -> String {
    if d.min_version.is_empty() {
        d.name.clone()
    } else {
        format!("{} {} or later", d.name, d.min_version)
    }
}

/// A step that installs an MSIX without a package it needs.
pub(crate) fn checks(project: &Project, root: &Path, package_files: &[String]) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    if provisioning(project).next().is_none() {
        return out;
    }
    let all = carried(root, package_files);
    for (i, _, script) in provisioning(project) {
        let used: Vec<&Carried> = all.iter().filter(|c| names(script, &c.file)).collect();
        for app in used.iter().filter(|c| !c.id.framework) {
            for need in &app.id.dependencies {
                if used.iter().any(|c| meets(&c.id, need, &app.id)) {
                    continue;
                }
                out.push(Diagnostic::warning(
                    format!("install[{i}].script"),
                    format!(
                        "{} needs {}, which this step does not install: where it is missing Windows adds the app without an error, and the app does not start. Get its .appx or .msix and add it with Add prerequisite… (`adtwrap prerequisite add`)",
                        app.file,
                        wanted(need)
                    ),
                ));
            }
        }
    }
    out
}

/// `script` with `file` (a path in `Files`) among the packages its MSIX is installed with;
/// `None` when the command is not written the way adtwrap writes it.
fn with_dependency(script: &str, file: &str) -> Option<String> {
    let path = format!(
        "(Join-Path -Path $adtSession.DirFiles -ChildPath {})",
        adtwrap_gen::ps::quote(file)
    );
    let mut at = None;
    let mut start = 0;
    for line in script.split_inclusive('\n') {
        if line.contains(PROVISION) && !line.trim_start().starts_with('#') {
            if at.is_some() || line.matches(PROVISION).count() != 1 {
                return None;
            }
            at = Some(if let Some((before, after)) = line.split_once(DEPENDENCY) {
                // Only a list this wrote: another value can already be a list of its own.
                after.starts_with("(Join-Path ").then_some(())?;
                (start + before.len() + DEPENDENCY.len(), format!("{path}, "))
            } else {
                let (before, _) = line.split_once(" -PackagePath ")?;
                if before.contains('@') || before.contains('#') {
                    return None;
                }
                (start + before.len(), format!(" {DEPENDENCY}{path}"))
            });
        }
        start += line.len();
    }
    let (at, text) = at?;
    Some(format!("{}{text}{}", &script[..at], &script[at..]))
}

/// Copies the package `info` describes into `Files\Prereqs` and adds it to the steps that
/// install an MSIX that needs it.
pub(crate) fn add(
    pd: &ProjectDir,
    info: &InstallerInfo,
    installer: &Path,
    variant: Option<&str>,
) -> Result<Vec<String>> {
    let name = &info.file_name;
    let id = info
        .msix
        .as_ref()
        .ok_or_else(|| Error::Other(format!("{name} does not read as an MSIX package")))?;
    if variant.is_some_and(|v| !v.trim().is_empty()) {
        return Err(Error::Other(format!(
            "{name} is installed by the step of the MSIX that needs it, so it takes no variant of its own"
        )));
    }
    let all = carried(&pd.root, &pd.package_files());
    let file = format!("{PREREQUISITES_DIR}\\{name}");
    let mut needed = Vec::new();
    let mut steps = Vec::new();
    let mut refused = None;
    for (i, action, script) in provisioning(&pd.project) {
        for app in all
            .iter()
            .filter(|c| !c.id.framework && names(script, &c.file))
        {
            needed.extend(app.id.dependencies.iter().map(wanted));
            let Some(need) = app.id.dependencies.iter().find(|d| is_named(id, d)) else {
                continue;
            };
            if names(script, &file) {
                refused = Some(format!("{name} is installed with {} already", app.file));
            } else if version(&id.version) < version(&need.min_version) {
                refused = Some(format!(
                    "{name} is version {}, and {} needs {}",
                    id.version,
                    app.file,
                    wanted(need)
                ));
            } else if !runs_with(id, &app.id) {
                refused = Some(format!(
                    "{name} is for {}, and {} is for {}",
                    id.architectures.join(", "),
                    app.file,
                    app.id.architectures.join(", ")
                ));
            } else if !steps.iter().any(|(j, _, _)| *j == i) {
                let text = with_dependency(script, &file).ok_or_else(|| {
                    Error::Other(format!(
                        "install step {} does not install {} the way adtwrap writes it; copy {name} into Files and give it to {PROVISION} with -DependencyPackagePath yourself",
                        i + 1,
                        app.file
                    ))
                })?;
                let mut changed = action.clone();
                changed.script = Some(text);
                steps.push((i, changed, app.file.clone()));
            }
        }
    }
    if steps.is_empty() {
        return Err(Error::Other(refused.unwrap_or_else(|| {
            needed.sort();
            needed.dedup();
            if needed.is_empty() {
                format!("no MSIX the package installs needs {}", id.name)
            } else {
                format!(
                    "no MSIX the package installs needs {}; needed: {}",
                    id.name,
                    needed.join(", ")
                )
            }
        })));
    }

    // The project file is checked first: the package is copied only for a change that can
    // be written.
    let mut ed = adtwrap_core::edit::Editor::open(&pd.file())?;
    for (i, action, _) in &steps {
        ed.replace("install", *i, action)?;
    }
    ed.finish()?;
    let mut changes = Vec::new();
    let copied = crate::prereq::copy_in(pd, info, installer, &mut changes)?;
    if let Err(e) = ed.save() {
        if let Some(dest) = copied {
            let _ = std::fs::remove_file(dest);
        }
        return Err(e.into());
    }
    for (_, _, app) in &steps {
        changes.push(format!(
            "added the prerequisite {} {}, installed with {app}",
            id.name, id.version
        ));
    }
    if !info.signature.as_ref().is_some_and(|s| s.valid) {
        changes.push(format!(
            "{name} has no valid signature: check where it comes from"
        ));
    }
    Ok(changes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;

    fn package(path: &Path, name: &str, version: &str, arch: &str, more: &str) {
        let xml = format!(
            r#"<Package><Identity Name="{name}" Publisher="CN=Contoso" Version="{version}" ProcessorArchitecture="{arch}" />{more}</Package>"#
        );
        let mut z = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        z.start_file("AppxManifest.xml", zip::write::SimpleFileOptions::default())
            .unwrap();
        z.write_all(xml.as_bytes()).unwrap();
        z.finish().unwrap();
    }

    const FRAMEWORK: &str = "<Properties><Framework>true</Framework></Properties>";
    const NEEDS: &str = r#"<Dependencies><PackageDependency Name="Contoso.Ui.2" MinVersion="2.10.0.0" Publisher="CN=Contoso" /><PackageDependency Name="Contoso.Runtime" MinVersion="1.0.0.0" Publisher="CN=Contoso" /></Dependencies>"#;

    fn found(root: &Path) -> Vec<Diagnostic> {
        let pd = ProjectDir::open(root).unwrap();
        checks(&pd.project, &pd.root, &pd.package_files())
    }

    #[test]
    fn what_an_msix_needs_is_missed_and_then_installed_with_it() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("Notes.msix");
        package(&app, "Contoso.Notes", "1.2.0.0", "x64", NEEDS);
        let info = adtwrap_inspect::inspect(&app).unwrap();
        assert!(
            info.notes.iter().any(|n| n.contains("Contoso.Ui.2")),
            "{:?}",
            info.notes
        );
        let root = dir.path().join("Project");
        let pd = ProjectDir::create(&root, adtwrap_inspect::suggest(&info).project).unwrap();
        std::fs::create_dir_all(pd.files_dir()).unwrap();
        std::fs::copy(&app, pd.files_dir().join("Notes.msix")).unwrap();
        let d = found(&root);
        assert_eq!(d.len(), 2, "{d:?}");
        assert_eq!(d[0].location, "install[0].script");
        assert!(d[0].message.contains("Contoso.Ui.2 2.10.0.0 or later"));

        let ui = dir.path().join("Ui.appx");
        let add = |p: &Path, v| crate::prereq::add_prerequisite(&root, p, v);
        let before = std::fs::read(pd.file()).unwrap();
        let refused = |version, arch, name, part: &str| {
            package(&ui, name, version, arch, FRAMEWORK);
            let e = add(&ui, None).unwrap_err().to_string();
            assert!(e.contains(part), "{e}");
        };
        // 2.9 is older than 2.10.
        refused("2.9.0.0", "x64", "Contoso.Ui.2", "is version 2.9.0.0");
        refused("2.10.0.0", "arm64", "Contoso.Ui.2", "is for arm64");
        refused(
            "2.10.0.0",
            "x64",
            "Contoso.Other",
            "needed: Contoso.Runtime",
        );
        package(&ui, "Contoso.Ui.2", "2.10.1.0", "x64", FRAMEWORK);
        assert!(add(&ui, Some("x64")).is_err());
        assert_eq!(std::fs::read(pd.file()).unwrap(), before);
        assert!(!pd.files_dir().join(PREREQUISITES_DIR).exists());

        let changes = add(&ui, None).unwrap();
        assert!(
            changes
                .iter()
                .any(|c| c
                    == "added the prerequisite Contoso.Ui.2 2.10.1.0, installed with Notes.msix"),
            "{changes:?}"
        );
        assert!(pd.files_dir().join(r"Prereqs\Ui.appx").is_file());
        assert_eq!(found(&root).len(), 1);
        assert!(add(&ui, None).unwrap_err().to_string().contains("already"));

        let runtime = dir.path().join("Bob's.msix");
        package(&runtime, "Contoso.Runtime", "1.0.0.0", "neutral", FRAMEWORK);
        add(&runtime, None).unwrap();
        assert!(found(&root).is_empty(), "{:?}", found(&root));
        let pd = ProjectDir::open(&root).unwrap();
        assert!(pd.project.prerequisites.is_empty());
        let script = pd.project.install[0].script.clone().unwrap();
        assert!(
            script.contains(r"Add-AppxProvisionedPackage -Online -DependencyPackagePath (Join-Path -Path $adtSession.DirFiles -ChildPath 'Prereqs\Bob''s.msix'), (Join-Path -Path $adtSession.DirFiles -ChildPath 'Prereqs\Ui.appx') -PackagePath "),
            "{script}"
        );
    }

    #[test]
    fn a_step_written_otherwise_is_left_alone() {
        for script in [
            "Add-AppxProvisionedPackage @params",
            "Add-AppxProvisionedPackage -Online -PackagePath $a -DependencyPackagePath $deps",
            "Add-AppxProvisionedPackage -Online -PackagePath $a\nAdd-AppxProvisionedPackage -Online -PackagePath $b",
            "# Add-AppxProvisionedPackage -Online -PackagePath $a",
            "Add-AppxProvisionedPackage `\n -PackagePath $a",
        ] {
            assert_eq!(with_dependency(script, "x.appx"), None, "{script}");
        }
    }

    #[test]
    fn a_file_is_named_by_its_whole_name() {
        assert!(names(r"-ChildPath 'Prereqs\Ui.appx'", r"Prereqs\ui.appx"));
        assert!(!names("-ChildPath 'MyUi.appx'", "Ui.appx"));
        assert!(!names("# 'Ui.appx'", "Ui.appx"));
    }
}
