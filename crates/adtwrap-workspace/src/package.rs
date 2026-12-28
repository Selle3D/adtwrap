//! One package version: `<root>\<Vendor>\<App>\<Version>` and its three folders.

use std::path::{Path, PathBuf};

use adtwrap_core::edit::Editor;
use adtwrap_core::{ASSETS_DIR, FILES_DIR, Inside, ProjectDir, SUPPORT_FILES_DIR};
use adtwrap_types::{PROJECT_FILE, Project};

use crate::{Error, Result, folder_name, io};

pub const DOCUMENTATION: &str = "Documentation";
pub const PROJECT: &str = "Project";
pub const RELEASE: &str = "Release";
pub const NOTES: &str = "NOTES.md";
pub const CHANGELOG: &str = "CHANGELOG.md";
/// The recorded test runs, in `Documentation`.
pub const TEST_RUNS: &str = "test-runs.json";
/// Where the package was published, in `Documentation`.
pub const PUBLISHED: &str = "published.json";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackagePath {
    pub root: PathBuf,
    pub vendor: String,
    pub app: String,
    pub version: String,
}

impl PackagePath {
    /// Folder names are cleaned for Windows; the project keeps the names as typed.
    pub fn new(root: &Path, vendor: &str, app: &str, version: &str) -> Result<Self> {
        let own = folder_name(vendor)?;
        if own.eq_ignore_ascii_case(crate::company::DIR) {
            return Err(Error::Invalid(format!(
                "`{vendor}` is the folder of the company's settings and cannot be a vendor"
            )));
        }
        Ok(Self {
            root: root.into(),
            vendor: own,
            app: folder_name(app)?,
            version: folder_name(version)?,
        })
    }

    /// The package a `Project` folder (or anything inside a version folder) belongs to.
    pub fn from_project_dir(root: &Path, project_dir: &Path) -> Option<Self> {
        let version_dir = if project_dir
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case(PROJECT))
        {
            project_dir.parent()?
        } else {
            project_dir
        };
        let rel = version_dir.strip_prefix(root).ok()?;
        let parts: Vec<String> = rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect();
        match parts.as_slice() {
            // The company's settings, not packages.
            [v, ..] if v.eq_ignore_ascii_case(crate::company::DIR) => None,
            [v, a, ver] => Some(Self {
                root: root.into(),
                vendor: v.clone(),
                app: a.clone(),
                version: ver.clone(),
            }),
            _ => None,
        }
    }

    pub fn dir(&self) -> PathBuf {
        self.root
            .join(&self.vendor)
            .join(&self.app)
            .join(&self.version)
    }
    pub fn app_dir(&self) -> PathBuf {
        self.root.join(&self.vendor).join(&self.app)
    }
    /// The package's folder for reading and writing without being led out of it: everyone
    /// who packages can write there, and could put a link in the way.
    pub fn inside(&self) -> Inside {
        Inside::new(&self.app_dir())
    }
    pub fn documentation(&self) -> PathBuf {
        self.dir().join(DOCUMENTATION)
    }
    pub fn project(&self) -> PathBuf {
        self.dir().join(PROJECT)
    }
    pub fn release(&self) -> PathBuf {
        self.dir().join(RELEASE)
    }
    pub fn release_psadt(&self) -> PathBuf {
        self.release().join("PSADT")
    }
    pub fn release_intune(&self) -> PathBuf {
        self.release().join("Intune")
    }
    pub fn release_detection(&self) -> PathBuf {
        self.release().join("Detection")
    }
    pub fn release_workspaceone(&self) -> PathBuf {
        self.release().join("WorkspaceONE")
    }

    pub fn exists(&self) -> bool {
        self.project().join(PROJECT_FILE).is_file()
    }

    /// Makes the version folder, which must not be there: of two packagers who make the
    /// same version at the same moment, one gets the folder and the other is told it
    /// exists. Looking first and making it after would let both through.
    fn claim(&self) -> Result<()> {
        let dir = self.dir();
        // A name can also be the short one Windows gave the settings folder (`ADTWRA~1`).
        let real = |p: PathBuf| std::fs::canonicalize(p).ok();
        if let Some(vendor) = real(self.root.join(&self.vendor))
            && real(self.root.join(crate::company::DIR)) == Some(vendor)
        {
            return Err(Error::Invalid(format!(
                "`{}` is the folder of the company's settings and cannot be a vendor",
                self.vendor
            )));
        }
        // Neither the vendor's nor the application's folder may be a link that leads elsewhere.
        let app = self.app_dir();
        Inside::new(&self.root)
            .create_dir_all(&app)
            .map_err(io(&app))?;
        match std::fs::create_dir(&dir) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                Err(Error::Exists(dir.display().to_string()))
            }
            Err(e) => Err(io(&dir)(e)),
        }
    }

    /// Creates the folders and writes the project. Refuses to touch an existing package.
    pub fn create(&self, project: Project, notes_template: &str) -> Result<ProjectDir> {
        self.claim()?;
        let inside = Inside::new(&self.root);
        for d in [self.documentation(), self.release()] {
            inside.create_dir_all(&d).map_err(io(&d))?;
        }
        let pd = ProjectDir::create(&self.project(), project)?;
        let notes = self.documentation().join(NOTES);
        inside
            .write(&notes, notes_template.as_bytes())
            .map_err(io(&notes))?;
        Ok(pd)
    }

    /// Other versions of the same application, newest first.
    pub fn siblings(&self) -> Vec<String> {
        let mut out: Vec<String> = std::fs::read_dir(self.app_dir())
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().join(PROJECT).join(PROJECT_FILE).is_file())
            .filter_map(|e| e.file_name().to_str().map(str::to_string))
            .filter(|v| *v != self.version)
            .collect();
        sort_versions_desc(&mut out);
        out
    }
}

pub fn sort_versions_desc(v: &mut [String]) {
    v.sort_by(|a, b| adtwrap_types::version::compare(b, a));
}

/// Installer media is not carried forward: the new version brings its own.
fn is_installer_media(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref(),
        Some("msi" | "exe" | "msp" | "msix" | "appx" | "zip" | "7z" | "wim" | "iso")
    )
}

/// Refuses a link (symbolic link or junction) where a new version copies from: copying
/// would follow it and turn whatever it points at into a real file of the new version. A
/// build refuses links in a package's files the same way.
fn refuse_link(path: &Path) -> Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_symlink() => Err(Error::Invalid(format!(
            "{} is a link; a new version copies only files and folders that are really there. Replace it with the file itself.",
            path.display()
        ))),
        _ => Ok(()),
    }
}

/// Copies the `Project` folder of `previous` to `next`, but for the files `skip` names.
fn copy_tree(
    previous: &PackagePath,
    next: &PackagePath,
    skip: &dyn Fn(&Path) -> bool,
) -> Result<()> {
    let (from, to) = (&previous.project(), next.project());
    let inside = previous.inside();
    for entry in walkdir::WalkDir::new(from) {
        let entry =
            entry.map_err(|e| Error::Invalid(format!("cannot read {}: {e}", from.display())))?;
        if entry.path_is_symlink() {
            refuse_link(entry.path())?;
        }
        let rel = entry
            .path()
            .strip_prefix(from)
            .expect("under the walk root");
        let dest = to.join(rel);
        if entry.file_type().is_dir() {
            std::fs::create_dir_all(&dest).map_err(io(&dest))?;
        } else if !skip(entry.path()) {
            inside
                .copy_from(&inside, entry.path(), &dest)
                .map_err(io(entry.path()))?;
        }
    }
    Ok(())
}

/// Starts `version` of the same application from `previous`.
///
/// The project, support files, assets, NOTES.md and the changelog come along; installer
/// media and the release do not. The version is set, the revision starts again at 01 and
/// the record of the old installer is dropped. Comments in `adtwrap.toml` survive.
pub fn new_version_from(previous: &PackagePath, version: &str) -> Result<PackagePath> {
    let next = PackagePath::new(&previous.root, &previous.vendor, &previous.app, version)?;
    if next.dir().exists() {
        return Err(Error::Exists(next.dir().display().to_string()));
    }
    if !previous.exists() {
        return Err(Error::Invalid(format!(
            "{} is not a package",
            previous.dir().display()
        )));
    }
    for dir in [previous.dir(), previous.project(), previous.documentation()] {
        refuse_link(&dir)?;
    }
    // From here the folder is this packager's: a colleague making the same version at the
    // same moment was refused, so removing it after a failure removes nothing of theirs.
    next.claim()?;
    let made = copy_version(previous, &next, version);
    if made.is_err() {
        // Nothing of a half-made version stays behind to block the next try.
        let _ = std::fs::remove_dir_all(next.dir());
    }
    made.map(|()| next)
}

fn copy_version(previous: &PackagePath, next: &PackagePath, version: &str) -> Result<()> {
    std::fs::create_dir_all(next.documentation()).map_err(io(next.documentation()))?;
    std::fs::create_dir_all(next.release()).map_err(io(next.release()))?;

    let housekeeping = |p: &Path| adtwrap_core::is_housekeeping(p);
    // The app's installers stay behind; the prerequisites' come along, as their entries do.
    let files = previous.project().join(FILES_DIR);
    let prerequisites = files.join(adtwrap_types::PREREQUISITES_DIR);
    copy_tree(previous, next, &|p| {
        housekeeping(p)
            || (p.starts_with(&files) && !p.starts_with(&prerequisites) && is_installer_media(p))
    })?;
    for dir in [FILES_DIR, SUPPORT_FILES_DIR, ASSETS_DIR] {
        std::fs::create_dir_all(next.project().join(dir)).map_err(io(next.project()))?;
    }
    for doc in [NOTES, CHANGELOG] {
        let src = previous.documentation().join(doc);
        refuse_link(&src)?;
        if src.is_file() {
            let inside = previous.inside();
            inside
                .copy_from(&inside, &src, &next.documentation().join(doc))
                .map_err(io(&src))?;
        }
    }

    let file = next.project().join(PROJECT_FILE);
    let mut ed = Editor::open(&file)?;
    let (_, old) = ed.finish()?;
    ed.set(&["app", "version"], Some(&version))?;
    // "Remove versions older than the one being installed" moves along with the version.
    for (i, rule) in old.upgrade.iter().enumerate() {
        if let adtwrap_types::UpgradeRule::Name { older_than, .. } = rule
            && older_than.as_deref() == Some(old.app.version.as_str())
        {
            let mut moved = rule.clone();
            if let adtwrap_types::UpgradeRule::Name { older_than, .. } = &mut moved {
                *older_than = Some(version.to_string());
            }
            ed.replace("upgrade", i, &moved)?;
        }
    }
    ed.set::<String>(&["app", "revision"], None)?;
    ed.set::<String>(&["source"], None)?;
    ed.save()?;
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use adtwrap_types::App;

    /// The company's settings folder is no vendor, under any of its names.
    #[test]
    fn a_package_is_never_made_in_the_settings_folder() {
        let dir = tempfile::tempdir().unwrap();
        let settings = dir.path().join(crate::company::DIR);
        std::fs::create_dir(&settings).unwrap();
        for vendor in [".adtwrap", ".ADTWRAP", ".adtwrap. "] {
            assert!(
                PackagePath::new(dir.path(), vendor, "templates", "1").is_err(),
                "{vendor}"
            );
        }
        let inside = settings.join("templates").join("1").join(PROJECT);
        assert!(PackagePath::from_project_dir(dir.path(), &inside).is_none());
        // Its short name, on a drive that has them.
        if dir.path().join("ADTWRA~1").is_dir() {
            let p = PackagePath::new(dir.path(), "ADTWRA~1", "templates", "1").unwrap();
            let project = Project::new(App::new("ADTWRA~1", "templates", "1"));
            assert!(p.create(project, "").is_err());
            assert!(!settings.join("templates").exists());
        }
    }

    /// Two packagers make the same package at the same moment: one gets it, the other is
    /// told it exists, and nothing of the two is mixed.
    #[test]
    fn the_same_package_made_twice_at_once_is_made_once() {
        let dir = tempfile::tempdir().unwrap();
        let made: Vec<bool> = std::thread::scope(|s| {
            let both: Vec<_> = ["first", "second"]
                .into_iter()
                .map(|who| {
                    let root = dir.path();
                    s.spawn(move || {
                        let p = PackagePath::new(root, "Igor Pavlov", "7-Zip", "24.09").unwrap();
                        let project = Project::new(App::new("Igor Pavlov", "7-Zip", "24.09"));
                        p.create(project, who).is_ok()
                    })
                })
                .collect();
            both.into_iter().map(|t| t.join().unwrap()).collect()
        });
        assert_eq!(made.iter().filter(|m| **m).count(), 1, "{made:?}");
    }

    /// A new version that is there already is left alone, whatever goes wrong after.
    #[test]
    fn a_version_someone_else_made_is_not_removed() {
        let dir = tempfile::tempdir().unwrap();
        let p = PackagePath::new(dir.path(), "Igor Pavlov", "7-Zip", "24.09").unwrap();
        p.create(
            Project::new(App::new("Igor Pavlov", "7-Zip", "24.09")),
            "notes",
        )
        .unwrap();
        let theirs = PackagePath::new(dir.path(), "Igor Pavlov", "7-Zip", "25.01").unwrap();
        std::fs::create_dir_all(theirs.project()).unwrap();
        std::fs::write(theirs.project().join("kept.txt"), "theirs").unwrap();
        assert!(matches!(
            new_version_from(&p, "25.01"),
            Err(Error::Exists(_))
        ));
        assert!(theirs.project().join("kept.txt").is_file());
    }

    #[test]
    fn create_and_new_version() {
        let dir = tempfile::tempdir().unwrap();
        let p = PackagePath::new(dir.path(), "Igor Pavlov", "7-Zip", "24.09").unwrap();
        let mut project = Project::new(App::new("Igor Pavlov", "7-Zip", "24.09"));
        project.app.revision = "03".into();
        project.upgrade.push(adtwrap_types::UpgradeRule::Name {
            name: "7-Zip".into(),
            name_match: Default::default(),
            application_type: Default::default(),
            older_than: Some("24.09".into()),
            exe_arguments: None,
            description: None,
        });
        project.source = Some(adtwrap_types::SourceInfo {
            file: "7z2409-x64.msi".into(),
            ..Default::default()
        });
        p.create(
            project,
            "## Handover to next version\nCheck associations.\n",
        )
        .unwrap();
        for d in [
            "Documentation",
            "Project/Files",
            "Project/SupportFiles",
            "Project/Assets",
            "Release",
        ] {
            assert!(p.dir().join(d).is_dir(), "{d}");
        }
        assert!(
            p.create(Project::new(App::new("a", "b", "c")), "").is_err(),
            "an existing package is never overwritten"
        );

        std::fs::write(p.project().join("Files/7z2409-x64.msi"), "msi").unwrap();
        std::fs::write(p.project().join("Files/settings.ini"), "ini").unwrap();
        std::fs::create_dir_all(p.project().join("Files/Prereqs")).unwrap();
        std::fs::write(p.project().join("Files/Prereqs/VC_redist.x64.exe"), "vc").unwrap();
        std::fs::write(p.project().join("SupportFiles/assoc.reg"), "reg").unwrap();
        std::fs::write(p.documentation().join(CHANGELOG), "# Changelog — 7-Zip\n").unwrap();
        std::fs::write(p.release().join("old.txt"), "x").unwrap();

        let next = new_version_from(&p, "25.01").unwrap();
        assert_eq!(
            next.dir(),
            dir.path().join("Igor Pavlov").join("7-Zip").join("25.01")
        );
        assert!(
            !next.project().join("Files/7z2409-x64.msi").exists(),
            "old installer stays behind"
        );
        assert!(next.project().join("Files/settings.ini").is_file());
        assert!(
            next.project()
                .join("Files/Prereqs/VC_redist.x64.exe")
                .is_file(),
            "prerequisites come along"
        );
        assert!(next.project().join("SupportFiles/assoc.reg").is_file());
        assert!(
            std::fs::read_to_string(next.documentation().join(NOTES))
                .unwrap()
                .contains("Check associations.")
        );
        assert!(next.documentation().join(CHANGELOG).is_file());
        assert!(!next.release().join("old.txt").exists());
        let pd = ProjectDir::open(&next.project()).unwrap();
        assert_eq!(pd.project.app.version, "25.01");
        assert!(matches!(
            &pd.project.upgrade[0],
            adtwrap_types::UpgradeRule::Name { older_than: Some(v), .. } if v == "25.01"
        ));
        assert_eq!(pd.project.app.revision, "01");
        assert!(pd.project.source.is_none());

        assert_eq!(next.siblings(), ["24.09"]);
        assert_eq!(
            PackagePath::from_project_dir(dir.path(), &next.project()),
            Some(next)
        );
    }

    pub(crate) fn junction(link: &Path, target: &Path) {
        let made = std::process::Command::new("cmd.exe")
            .arg("/c")
            .arg("mklink")
            .arg("/J")
            .arg(link)
            .arg(target)
            .output()
            .unwrap();
        assert!(made.status.success());
    }

    /// No package or version is made where a linked vendor or application folder leads.
    #[test]
    fn a_package_is_not_made_through_a_link() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("Contoso");
        let p = PackagePath::new(&root, "V", "App", "1.0").unwrap();
        p.create(Project::new(App::new("V", "App", "1.0")), "")
            .unwrap();
        for linked in [p.app_dir(), root.join("V")] {
            let elsewhere = tmp.path().join("elsewhere");
            std::fs::rename(&linked, &elsewhere).unwrap();
            junction(&linked, &elsewhere);
            let count = || walkdir::WalkDir::new(&elsewhere).into_iter().count();
            let before = count();
            let new = PackagePath::new(&root, "V", "App", "2.0").unwrap();
            let project = Project::new(App::new("V", "App", "2.0"));
            for e in [
                new.create(project, "").err().unwrap(),
                new_version_from(&p, "3.0").unwrap_err(),
            ] {
                assert!(e.to_string().contains("is a link"), "{e}");
            }
            assert_eq!(count(), before);
            std::fs::remove_dir(&linked).unwrap();
            std::fs::rename(&elsewhere, &linked).unwrap();
        }
    }

    /// A link in the previous version is refused, not followed into the new one, and no
    /// half-made version is left behind.
    #[test]
    fn links_are_not_copied_into_a_new_version() {
        let dir = tempfile::tempdir().unwrap();
        let outside = dir.path().join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("secret.txt"), "x").unwrap();
        let p = PackagePath::new(dir.path(), "Igor Pavlov", "7-Zip", "24.09").unwrap();
        p.create(Project::new(App::new("Igor Pavlov", "7-Zip", "24.09")), "")
            .unwrap();

        junction(&p.project().join("SupportFiles/linked"), &outside);
        let e = new_version_from(&p, "25.01").unwrap_err();
        assert!(e.to_string().contains("is a link"), "{e}");
        let next = PackagePath::new(dir.path(), "Igor Pavlov", "7-Zip", "25.01").unwrap();
        assert!(!next.dir().exists(), "a half-made version stays behind");

        std::fs::remove_dir(p.project().join("SupportFiles/linked")).unwrap();
        std::fs::remove_dir_all(p.documentation()).unwrap();
        junction(&p.documentation(), &outside);
        let e = new_version_from(&p, "25.01").unwrap_err();
        assert!(e.to_string().contains("is a link"), "{e}");
        assert!(!next.dir().exists());
    }
}
