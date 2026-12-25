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
    /// Who approved the current build, and when: "A. Selle on 2026-11-19".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved: Option<String>,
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
    #[serde(default)]
    built_at: Option<String>,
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

    /// Brings the index in line with the folders without reading the packages again: a
    /// version folder the index does not know is read and added, and an entry whose folder
    /// is gone is dropped. What the index says about the others stays; adtwrap keeps it
    /// current as packages are made, built, tested and published. On a share this is a
    /// listing of three folder levels, where [`scan`] reads four files in every package.
    /// What a folder that cannot be read right now holds stays in the index. Returns what
    /// was added and what was dropped.
    pub fn reconcile(&mut self, root: &Path) -> (Vec<Entry>, Vec<Entry>) {
        let key = |v: &str, a: &str, n: &str| {
            format!(
                "{}/{}/{}",
                v.to_lowercase(),
                a.to_lowercase(),
                n.to_lowercase()
            )
        };
        let mut found = std::collections::BTreeSet::new();
        // The parts under `root` of folders that could not be listed.
        let mut unread: Vec<std::path::PathBuf> = Vec::new();
        let mut list = |p: &Path| {
            try_subfolders(p).unwrap_or_else(|_| {
                unread.push(p.strip_prefix(root).unwrap_or(p).to_path_buf());
                Vec::new()
            })
        };
        let mut added = Vec::new();
        let known: std::collections::BTreeSet<String> = self
            .entries
            .iter()
            .map(|e| key(&e.vendor, &e.app, &e.version))
            .collect();
        for vendor in list(root) {
            for app in list(&vendor) {
                for version in list(&app) {
                    let Some(p) = PackagePath::from_project_dir(root, &version) else {
                        continue;
                    };
                    let k = key(&p.vendor, &p.app, &p.version);
                    if known.contains(&k) {
                        found.insert(k);
                    } else if p.exists() {
                        added.push(entry_for(&p));
                    }
                }
            }
        }
        let (kept, dropped): (Vec<Entry>, Vec<Entry>) = std::mem::take(&mut self.entries)
            .into_iter()
            .partition(|e| {
                found.contains(&key(&e.vendor, &e.app, &e.version))
                    || unread
                        .iter()
                        .any(|u| Path::new(&e.vendor).join(&e.app).starts_with(u))
            });
        self.entries = kept;
        self.entries.extend(added.iter().cloned());
        self.sort();
        (added, dropped)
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
    // The approval of this build: the one it was given for, built at the same moment.
    let approved = manifest
        .as_ref()
        .and_then(|m| m.built_at.clone())
        .and_then(|at| {
            crate::approval::read(p)
                .filter(|a| a.built_at == at)
                .map(|a| a.short())
        });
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
        approved,
    }
}

fn date_of(t: std::time::SystemTime) -> String {
    crate::clock::date_of(t)
}

/// Rebuilds the index by walking `<root>\<Vendor>\<App>\<Version>\Project`. Only three
/// directory levels are listed; nothing inside a package is read except its manifest.
pub fn scan(root: &Path) -> Result<Index> {
    let mut index = Index {
        schema: 1,
        entries: Vec::new(),
    };
    for vendor in subfolders(root) {
        for app in subfolders(&vendor) {
            for version in subfolders(&app) {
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

/// The folders in `p`, without those whose name starts with a dot.
fn subfolders(p: &Path) -> Vec<std::path::PathBuf> {
    try_subfolders(p).unwrap_or_default()
}

/// [`subfolders`], saying when `p` is there but could not be listed.
fn try_subfolders(p: &Path) -> std::io::Result<Vec<std::path::PathBuf>> {
    let entries = match std::fs::read_dir(p) {
        Ok(d) => d.collect::<std::io::Result<Vec<_>>>()?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(e),
    };
    Ok(entries
        .into_iter()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
        .filter(|p| {
            !p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with('.'))
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use adtwrap_types::{App, Project};

    /// The check at start lists folders and reads only what is new: what the index says
    /// about a package it knows stays, a new folder is added and a removed one dropped.
    #[test]
    fn the_index_is_checked_against_the_folders_without_reading_every_package() {
        let dir = tempfile::tempdir().unwrap();
        let make = |ver: &str| {
            let p = PackagePath::new(dir.path(), "Igor Pavlov", "7-Zip", ver).unwrap();
            p.create(Project::new(App::new("Igor Pavlov", "7-Zip", ver)), "")
                .unwrap();
            p
        };
        make("23.01");
        let gone = make("24.09");
        let mut idx = scan(dir.path()).unwrap();
        // What only the index knows about a package is kept by the check.
        idx.entries[0].packager = Some("from the index".into());
        let kept = idx.entries[0].version.clone();

        std::fs::remove_dir_all(gone.dir()).unwrap();
        make("25.01");
        std::fs::create_dir_all(dir.path().join("Igor Pavlov").join("7-Zip").join("empty"))
            .unwrap();
        let (added, dropped) = idx.reconcile(dir.path());
        let versions = |es: &[Entry]| es.iter().map(|e| e.version.clone()).collect::<Vec<_>>();
        assert_eq!(versions(&added), ["25.01"]);
        assert_eq!(versions(&dropped), ["24.09"]);
        assert_eq!(idx.entries.len(), 2);
        if kept == "23.01" {
            let e = idx.entries.iter().find(|e| e.version == "23.01").unwrap();
            assert_eq!(e.packager.as_deref(), Some("from the index"));
        }
        // A folder that cannot be listed says nothing about what it held.
        #[cfg(windows)]
        {
            let app = dir.path().join("Igor Pavlov").join("7-Zip");
            let icacls = |args: &[&str]| {
                let out = std::process::Command::new("icacls.exe")
                    .arg(&app)
                    .args(args)
                    .output()
                    .unwrap();
                assert!(out.status.success(), "{out:?}");
            };
            icacls(&["/deny", "*S-1-1-0:(RD)"]);
            let listed = try_subfolders(&app);
            let (added, dropped) = idx.reconcile(dir.path());
            icacls(&["/remove:d", "*S-1-1-0"]);
            assert!(listed.is_err());
            assert!(added.is_empty() && dropped.is_empty(), "{dropped:?}");
            assert_eq!(idx.entries.len(), 2);
        }
        // Nothing to do the second time.
        let (added, dropped) = idx.reconcile(dir.path());
        assert!(added.is_empty() && dropped.is_empty());
    }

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
        assert!(e.approved.is_none());
        // An approval counts for the build it was given for, not for a later one.
        let approval = |built_at: &str| crate::approval::Approval {
            by: "B. Reviewer".into(),
            at: "2026-10-25T09:00:00+02:00".into(),
            note: String::new(),
            manifest_sha256: "ab".into(),
            built_by: "A. Selle".into(),
            built_at: built_at.into(),
            account: String::new(),
            built_account: String::new(),
        };
        std::fs::write(
            p.release_detection().join(MANIFEST),
            r#"{"built":"2026-10-17","built_at":"2026-10-17T10:00:00+02:00","packager":"A. Selle","warnings":["x"]}"#,
        )
        .unwrap();
        crate::approval::write(&p, &approval("2026-10-17T10:00:00+02:00")).unwrap();
        assert_eq!(
            entry_for(&p).approved.as_deref(),
            Some("B. Reviewer on 2026-10-25")
        );
        crate::approval::write(&p, &approval("2026-10-16T10:00:00+02:00")).unwrap();
        assert!(entry_for(&p).approved.is_none());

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
        assert_eq!(date_of(now), crate::clock::LocalTime::now().date());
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
                    approved: None,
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
