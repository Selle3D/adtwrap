//! `<root>\.adtwrap\index.json`: one line per package version, so the package tree of a
//! company with a thousand applications opens at once, even from a network share.
//!
//! The index is a cache. [`scan`] rebuilds it from the folders; [`Index::upsert`] keeps it
//! current after a build or a new package; the window shows the index first and checks
//! it against the disk in the background.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::company::DIR;
use crate::package::{PROJECT, PUBLISHED, PackagePath, TEST_RUNS};
use crate::{Result, io};

pub const FILE: &str = "index.json";
pub const MANIFEST: &str = "adtwrap-manifest.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    /// Never built.
    None,
    Built,
    /// Built with warnings.
    Warn,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub vendor: String,
    pub app: String,
    pub version: String,
    pub status: Status,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub built: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub packager: Option<String>,
    #[serde(default)]
    pub warnings: u32,
    /// Last change to the project file, `yyyy-MM-dd`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed: Option<String>,
    /// How the last recorded test went; `None` before the first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tested: Option<Tested>,
    /// When it was last published, as recorded in `Documentation\published.json`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published: Option<String>,
}

/// The outcome of the last test of a package: the runs recorded at the same time as the
/// last one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tested {
    Passed,
    /// Every step succeeded, but the uninstall left something behind.
    LeftBehind,
    Failed,
}

/// What the index reads of a recorded test run (`adtwrap_gen::docs::TestRun`).
#[derive(Debug, Deserialize)]
struct RunSummary {
    #[serde(default)]
    when: String,
    #[serde(default)]
    exit_code: i64,
    #[serde(default)]
    check: Option<CheckSummary>,
    #[serde(default)]
    footprint: Option<FootprintSummary>,
}

#[derive(Debug, Deserialize)]
struct CheckSummary {
    passed: bool,
}

#[derive(Debug, Deserialize)]
struct FootprintSummary {
    verdict: adtwrap_types::footprint::Verdict,
}

/// One line of `published.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Published {
    /// The tool: `Configuration Manager`, `Intune`, ...
    pub to: String,
    /// `yyyy-MM-dd HH:mm`
    pub when: String,
    #[serde(default)]
    pub by: String,
    /// The tool's own id for what was published: the Intune app's id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

/// Judges the last test among `runs`, oldest first. A step counts by its check when it has
/// one (an uninstall of nothing may end with 1605), else by its exit code.
fn judge(runs: &[RunSummary]) -> Option<Tested> {
    let when = &runs.last()?.when;
    let first = runs
        .iter()
        .rposition(|t| t.when != *when)
        .map_or(0, |i| i + 1);
    let last = &runs[first..];
    let failed = last.iter().any(|t| match &t.check {
        Some(c) => !c.passed,
        None => !matches!(t.exit_code, 0 | 1641 | 3010),
    });
    let left = last.iter().any(|t| {
        t.footprint
            .as_ref()
            .is_some_and(|f| f.verdict == adtwrap_types::footprint::Verdict::LeftBehind)
    });
    Some(if failed {
        Tested::Failed
    } else if left {
        Tested::LeftBehind
    } else {
        Tested::Passed
    })
}

/// The publications recorded for a package, oldest first.
pub fn published(p: &PackagePath) -> Vec<Published> {
    std::fs::read_to_string(p.documentation().join(PUBLISHED))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

/// Adds a publication to `published.json`. A file that is there but cannot be read is an
/// error: written over, the publications in it would be gone.
pub fn record_published(p: &PackagePath, entry: Published) -> Result<()> {
    let dir = p.documentation();
    let file = dir.join(PUBLISHED);
    let mut all: Vec<Published> = match std::fs::read_to_string(&file) {
        Ok(text) => serde_json::from_str(&text)
            .map_err(|e| crate::Error::Parse(file.display().to_string(), e.to_string()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(io(&file)(e)),
    };
    all.push(entry);
    std::fs::create_dir_all(&dir).map_err(io(&dir))?;
    crate::write_file(
        &file,
        &serde_json::to_string_pretty(&all).expect("publications serialise"),
    )
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Index {
    pub schema: u32,
    pub entries: Vec<Entry>,
}

/// What a build leaves in `Release\Detection\adtwrap-manifest.json` that the index reads.
#[derive(Debug, Deserialize)]
struct ManifestSummary {
    built: Option<String>,
    packager: Option<String>,
    #[serde(default)]
    warnings: Vec<serde_json::Value>,
}

impl Index {
    pub fn load(root: &Path) -> Option<Self> {
        let text = std::fs::read_to_string(root.join(DIR).join(FILE)).ok()?;
        serde_json::from_str(&text).ok()
    }

    pub fn save(&self, root: &Path) -> Result<()> {
        let dir = root.join(DIR);
        std::fs::create_dir_all(&dir).map_err(io(&dir))?;
        crate::write_file(
            &dir.join(FILE),
            &serde_json::to_string(self).expect("index serialises"),
        )
    }

    pub fn upsert(&mut self, entry: Entry) {
        let same = |e: &Entry| {
            e.vendor.eq_ignore_ascii_case(&entry.vendor)
                && e.app.eq_ignore_ascii_case(&entry.app)
                && e.version.eq_ignore_ascii_case(&entry.version)
        };
        match self.entries.iter_mut().find(|e| same(e)) {
            Some(e) => *e = entry,
            None => self.entries.push(entry),
        }
        self.sort();
    }

    pub fn remove(&mut self, p: &PackagePath) {
        self.entries
            .retain(|e| !(e.vendor == p.vendor && e.app == p.app && e.version == p.version));
    }

    fn sort(&mut self) {
        self.entries.sort_by(|a, b| {
            (a.vendor.to_ascii_lowercase(), a.app.to_ascii_lowercase())
                .cmp(&(b.vendor.to_ascii_lowercase(), b.app.to_ascii_lowercase()))
        });
    }

    pub fn app_count(&self) -> usize {
        let mut apps: Vec<(String, String)> = self
            .entries
            .iter()
            .map(|e| (e.vendor.to_ascii_lowercase(), e.app.to_ascii_lowercase()))
            .collect();
        apps.dedup();
        apps.len()
    }
}

/// The index entry for one package, read from its folders.
pub fn entry_for(p: &PackagePath) -> Entry {
    let manifest = std::fs::read_to_string(p.release().join("Detection").join(MANIFEST))
        .ok()
        .and_then(|t| serde_json::from_str::<ManifestSummary>(&t).ok());
    let changed = std::fs::metadata(p.project().join(adtwrap_types::PROJECT_FILE))
        .and_then(|m| m.modified())
        .ok()
        .map(date_of);
    let (status, built, packager, warnings) = match manifest {
        None => (Status::None, None, None, 0),
        Some(m) => {
            let w = m.warnings.len() as u32;
            (
                if w > 0 { Status::Warn } else { Status::Built },
                m.built,
                m.packager,
                w,
            )
        }
    };
    let tested = std::fs::read_to_string(p.documentation().join(TEST_RUNS))
        .ok()
        .and_then(|t| serde_json::from_str::<Vec<RunSummary>>(&t).ok())
        .and_then(|runs| judge(&runs));
    let published = published(p).pop().map(|x| x.when);
    Entry {
        vendor: p.vendor.clone(),
        app: p.app.clone(),
        version: p.version.clone(),
        status,
        built,
        packager,
        warnings,
        changed,
        tested,
        published,
    }
}

fn date_of(t: std::time::SystemTime) -> String {
    chrono::DateTime::<chrono::Local>::from(t)
        .format("%Y-%m-%d")
        .to_string()
}

/// Rebuilds the index by walking `<root>\<Vendor>\<App>\<Version>\Project`. Only three
/// directory levels are listed; nothing inside a package is read except its manifest.
pub fn scan(root: &Path) -> Result<Index> {
    let mut index = Index {
        schema: 1,
        entries: Vec::new(),
    };
    let dirs = |p: &Path| -> Vec<std::path::PathBuf> {
        std::fs::read_dir(p)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .map(|e| e.path())
            .filter(|p| {
                !p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with('.'))
            })
            .collect()
    };
    for vendor in dirs(root) {
        for app in dirs(&vendor) {
            for version in dirs(&app) {
                if !version
                    .join(PROJECT)
                    .join(adtwrap_types::PROJECT_FILE)
                    .is_file()
                {
                    continue;
                }
                if let Some(p) = PackagePath::from_project_dir(root, &version) {
                    index.entries.push(entry_for(&p));
                }
            }
        }
    }
    index.sort();
    Ok(index)
}

#[cfg(test)]
mod tests {
    use super::*;
    use adtwrap_types::{App, Project};

    #[test]
    fn scan_upsert_and_reload() {
        let dir = tempfile::tempdir().unwrap();
        for (v, a, ver) in [
            ("Mozilla", "Firefox ESR", "140.3.0"),
            ("Igor Pavlov", "7-Zip", "24.09"),
            ("Igor Pavlov", "7-Zip", "23.01"),
        ] {
            PackagePath::new(dir.path(), v, a, ver)
                .unwrap()
                .create(Project::new(App::new(v, a, ver)), "")
                .unwrap();
        }
        std::fs::create_dir_all(dir.path().join(".adtwrap")).unwrap();
        std::fs::create_dir_all(dir.path().join("Stray").join("NotAPackage").join("1.0")).unwrap();

        let p = PackagePath::new(dir.path(), "Igor Pavlov", "7-Zip", "24.09").unwrap();
        std::fs::create_dir_all(p.release_detection()).unwrap();
        std::fs::write(
            p.release_detection().join(MANIFEST),
            r#"{"built":"2026-10-17","packager":"A. Selle","warnings":["x"]}"#,
        )
        .unwrap();

        let mut idx = scan(dir.path()).unwrap();
        assert_eq!(idx.entries.len(), 3);
        assert_eq!(idx.app_count(), 2);
        let e = idx.entries.iter().find(|e| e.version == "24.09").unwrap();
        assert_eq!(
            (e.status, e.warnings, e.packager.as_deref()),
            (Status::Warn, 1, Some("A. Selle"))
        );
        assert!(e.changed.as_deref().is_some_and(|d| d.len() == 10));

        assert_eq!((e.tested, e.published.as_deref()), (None, None));
        std::fs::create_dir_all(p.documentation()).unwrap();
        std::fs::write(
            p.documentation().join(TEST_RUNS),
            r#"[{"when":"10:00","exit_code":1603},
                {"when":"11:00","exit_code":0},
                {"when":"11:00","exit_code":0,"footprint":{"verdict":"left_behind"}}]"#,
        )
        .unwrap();
        record_published(
            &p,
            Published {
                to: "Configuration Manager".into(),
                when: "2026-10-24 12:00".into(),
                by: "A. Selle".into(),
                id: None,
            },
        )
        .unwrap();
        let e = &entry_for(&p);
        assert_eq!(
            (e.tested, e.published.as_deref()),
            (Some(Tested::LeftBehind), Some("2026-10-24 12:00"))
        );

        idx.upsert(Entry {
            status: Status::Built,
            warnings: 0,
            ..e.clone()
        });
        assert_eq!(idx.entries.len(), 3);
        idx.save(dir.path()).unwrap();
        assert_eq!(Index::load(dir.path()).unwrap(), idx);
    }

    /// The full rescan of 1000 applications × 3 versions on a local disk.
    #[test]
    fn thousand_apps_scan_quickly() {
        let dir = tempfile::tempdir().unwrap();
        for a in 0..1000 {
            for v in 0..3 {
                let project = dir
                    .path()
                    .join(format!("Vendor {}", a % 120))
                    .join(format!("App {a}"))
                    .join(format!("1.{v}.0"))
                    .join(PROJECT);
                std::fs::create_dir_all(&project).unwrap();
                std::fs::write(project.join(adtwrap_types::PROJECT_FILE), "").unwrap();
            }
        }
        let t = std::time::Instant::now();
        let idx = scan(dir.path()).unwrap();
        let ms = t.elapsed().as_millis();
        assert_eq!(idx.entries.len(), 3000);
        assert_eq!(idx.app_count(), 1000);
        assert!(ms < 2000, "scan took {ms} ms");
        eprintln!("scanned 3000 versions in {ms} ms");
    }

    #[test]
    fn dates_are_local() {
        let now = std::time::SystemTime::now();
        assert_eq!(
            date_of(now),
            chrono::Local::now().format("%Y-%m-%d").to_string()
        );
    }

    /// A thousand applications with three versions each: the index must load fast.
    #[test]
    fn thousand_apps_index_loads_quickly() {
        let dir = tempfile::tempdir().unwrap();
        let mut idx = Index {
            schema: 1,
            entries: Vec::new(),
        };
        for a in 0..1000 {
            for v in 0..3 {
                idx.entries.push(Entry {
                    vendor: format!("Vendor {}", a % 120),
                    app: format!("App {a}"),
                    version: format!("1.{v}.0"),
                    status: Status::Built,
                    built: Some("2026-10-17".into()),
                    packager: Some("A. Selle".into()),
                    warnings: 0,
                    changed: Some("2026-10-17".into()),
                    tested: Some(Tested::Passed),
                    published: None,
                });
            }
        }
        idx.save(dir.path()).unwrap();
        let t = std::time::Instant::now();
        let back = Index::load(dir.path()).unwrap();
        let ms = t.elapsed().as_millis();
        assert_eq!(back.entries.len(), 3000);
        assert!(ms < 200, "index load took {ms} ms");
    }
}
