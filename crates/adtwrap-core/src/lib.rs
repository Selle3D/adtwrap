//! Domain model, project file load/save and validation.
//!
//! The model itself lives in `adtwrap-types` so the window can share it; this crate adds
//! everything that touches the disk or needs the catalog.

use std::path::{Path, PathBuf};

use adtwrap_types::{PROJECT_FILE, Project};

pub mod edit;
mod inside;
pub mod validate;
mod write;

pub use inside::Inside;
pub use write::{busy_retry, write_atomic};

pub const FILES_DIR: &str = "Files";
pub const SUPPORT_FILES_DIR: &str = "SupportFiles";
pub const ASSETS_DIR: &str = "Assets";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("no {PROJECT_FILE} in {0}")]
    NotFound(PathBuf),
    #[error("could not read {path}: {source}")]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("could not write {path}: {source}")]
    Write {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("{path} is not a valid project file:\n{message}")]
    Parse { path: PathBuf, message: String },
    #[error("could not edit {path}: {message}")]
    Edit { path: PathBuf, message: String },
}

pub type Result<T> = std::result::Result<T, Error>;

/// `root.join(rel)`, but only when `rel` is a plain relative path that stays inside
/// `root` (see [`adtwrap_types::relpath`]). Checked before the disk is touched, so a value
/// naming a network share is never opened.
pub fn join_inside(root: &Path, rel: &str) -> Option<PathBuf> {
    adtwrap_types::relpath::relative_path_problem(rel)
        .is_none()
        .then(|| root.join(rel))
}

/// The project folder at `root` for writing, through no link: neither in it nor in its
/// place, nor in that of the version folder a package's `Project` lies in.
pub fn project_inside(root: &Path) -> Inside {
    let up = match root.file_name() {
        Some(n) if n.eq_ignore_ascii_case("Project") => 2,
        _ => 1,
    };
    let at = [up, 1]
        .into_iter()
        .filter_map(|n| root.ancestors().nth(n))
        .find(|p| !p.as_os_str().is_empty());
    Inside::new(at.unwrap_or(root))
}

/// Writes the project file `path`, whole or not at all and through no link.
pub(crate) fn write_project(path: &Path, text: &str) -> Result<()> {
    // Absolute, so the folders above it are known also when it was named without them.
    let full = std::path::absolute(path).unwrap_or_else(|_| path.into());
    project_inside(full.parent().unwrap_or(&full))
        .write(&full, text.as_bytes())
        .map_err(|source| Error::Write {
            path: path.into(),
            source,
        })
}

/// A project folder: `adtwrap.toml` plus `Files`, `SupportFiles` and `Assets`.
#[derive(Debug, Clone)]
pub struct ProjectDir {
    pub root: PathBuf,
    pub project: Project,
}

impl ProjectDir {
    /// Opens `path`, which may be the project file or the folder holding it.
    pub fn open(path: &Path) -> Result<Self> {
        let file = if path.is_dir() {
            // The version folder holds the project in `Project`; a packager stands there.
            let inside = path.join("Project").join(PROJECT_FILE);
            if !path.join(PROJECT_FILE).is_file() && inside.is_file() {
                inside
            } else {
                path.join(PROJECT_FILE)
            }
        } else {
            path.to_path_buf()
        };
        if !file.is_file() {
            return Err(Error::NotFound(path.to_path_buf()));
        }
        let text = std::fs::read_to_string(&file).map_err(|source| Error::Read {
            path: file.clone(),
            source,
        })?;
        let project = parse(&file, &text)?;
        // Absolute, so `.` or `Project` finds its place in the company like a full path.
        let file = std::path::absolute(&file).unwrap_or(file);
        let root = file.parent().map(Path::to_path_buf).unwrap_or_default();
        Ok(Self { root, project })
    }

    pub fn file(&self) -> PathBuf {
        self.root.join(PROJECT_FILE)
    }

    pub fn files_dir(&self) -> PathBuf {
        self.root.join(FILES_DIR)
    }

    pub fn support_files_dir(&self) -> PathBuf {
        self.root.join(SUPPORT_FILES_DIR)
    }

    pub fn assets_dir(&self) -> PathBuf {
        self.root.join(ASSETS_DIR)
    }

    /// Creates the folder layout and writes the project file from scratch.
    pub fn create(root: &Path, project: Project) -> Result<Self> {
        for dir in [
            root.to_path_buf(),
            root.join(FILES_DIR),
            root.join(SUPPORT_FILES_DIR),
            root.join(ASSETS_DIR),
        ] {
            std::fs::create_dir_all(&dir).map_err(|source| Error::Write {
                path: dir.clone(),
                source,
            })?;
        }
        let me = Self {
            root: root.to_path_buf(),
            project,
        };
        me.write_fresh()?;
        Ok(me)
    }

    /// Rewrites the whole project file from the model. Comments are lost; use
    /// [`edit`] for changes to an existing file.
    pub fn write_fresh(&self) -> Result<()> {
        write_project(&self.file(), &to_toml(&self.project))
    }

    /// File names in `Files` and `SupportFiles`, for completion and validation.
    pub fn package_files(&self) -> Vec<String> {
        let mut out = Vec::new();
        for dir in [self.files_dir(), self.support_files_dir()] {
            collect_files(&dir, &dir, &mut out);
        }
        out.sort();
        out
    }
}

fn collect_files(base: &Path, dir: &Path, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_files(base, &path, out);
        } else if !is_housekeeping(&path)
            && let Ok(rel) = path.strip_prefix(base)
        {
            out.push(rel.to_string_lossy().replace('/', "\\"));
        }
    }
}

/// Version-control placeholders and the like, never copied into a package.
pub fn is_housekeeping(path: &Path) -> bool {
    matches!(
        path.file_name().and_then(|n| n.to_str()),
        Some(
            ".gitkeep"
                | ".gitignore"
                | ".gitattributes"
                | "Thumbs.db"
                | "desktop.ini"
                | ".DS_Store"
                | ".adtwrap.lock"
        )
    )
}

pub fn parse(path: &Path, text: &str) -> Result<Project> {
    toml::from_str(text).map_err(|e| Error::Parse {
        path: path.to_path_buf(),
        message: e.to_string(),
    })
}

/// Serialises a project with a short header comment.
pub fn to_toml(project: &Project) -> String {
    let body = toml::to_string(project).expect("the project model always serialises");
    format!(
        "# adtwrap project. Edit here or in the adtwrap window; both keep this file the truth.\n\n{body}"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use adtwrap_types::App;

    #[test]
    fn create_open_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Project");
        let created = ProjectDir::create(
            &root,
            Project::new(App::new("Igor Pavlov", "7-Zip", "24.09")),
        )
        .unwrap();
        assert!(root.join("Files").is_dir() && root.join("Assets").is_dir());
        std::fs::write(root.join("Files").join(".gitkeep"), "").unwrap();
        std::fs::write(root.join("Files").join("7z.msi"), "x").unwrap();
        let opened = ProjectDir::open(&root.join(PROJECT_FILE)).unwrap();
        assert_eq!(opened.project, created.project);
        assert_eq!(opened.package_files(), vec!["7z.msi".to_string()]);
    }

    /// The project file is not written through a link in the place of the project's folder
    /// or the version's, nor over one in its own.
    #[cfg(windows)]
    #[test]
    fn the_project_file_is_not_written_through_a_link() {
        let tmp = tempfile::tempdir().unwrap();
        let version = tmp.path().join("App").join("1.0");
        let root = version.join("Project");
        let pd = ProjectDir::create(&root, Project::new(App::new("V", "App", "1.0"))).unwrap();
        let elsewhere = tmp.path().join("elsewhere");
        for linked in [&root, &version] {
            std::fs::rename(linked, &elsewhere).unwrap();
            let made = std::process::Command::new("cmd.exe")
                .args(["/c", "mklink", "/J"])
                .arg(linked)
                .arg(&elsewhere)
                .output()
                .unwrap();
            assert!(made.status.success());
            let before = std::fs::read_to_string(pd.file()).unwrap();
            let mut changed = pd.clone();
            changed.project.app.version = "2.0".into();
            let mut ed = edit::Editor::open(&pd.file()).unwrap();
            ed.set(&["app", "version"], Some(&"2.0")).unwrap();
            for e in [
                changed.write_fresh().unwrap_err(),
                ed.save().map(drop).unwrap_err(),
            ] {
                assert!(e.to_string().contains("is a link"), "{e}");
            }
            assert_eq!(std::fs::read_to_string(pd.file()).unwrap(), before);
            std::fs::remove_dir(linked).unwrap();
            std::fs::rename(&elsewhere, linked).unwrap();
        }
        // Without the links it is saved, by its full name and by a shorter one.
        let mut ed = edit::Editor::open(&pd.file()).unwrap();
        ed.set(&["app", "version"], Some(&"2.0")).unwrap();
        assert_eq!(ed.save().unwrap().app.version, "2.0");
        for (folder, up) in [
            (root.as_path(), tmp.path().join("App")),
            (Path::new(r"C:\Project"), r"C:\".into()),
            (Path::new(r"D:\Work\Own"), r"D:\Work".into()),
            (Path::new("Project"), "Project".into()),
        ] {
            assert_eq!(project_inside(folder).root(), up);
        }
    }

    #[test]
    fn parse_error_names_the_file() {
        let err = parse(Path::new("x/adtwrap.toml"), "[app]\nvendor = 1").unwrap_err();
        assert!(err.to_string().contains("adtwrap.toml"));
    }
}
