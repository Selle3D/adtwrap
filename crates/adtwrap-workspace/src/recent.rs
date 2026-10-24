//! What the window had open: `%APPDATA%\adtwrap\recent.toml`, beside the settings.
//!
//! Kept apart from `settings.toml` because it changes at every step the packager clicks,
//! and a broken or missing file only means nothing is reopened.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{Result, read_toml, write_toml};

pub const FILE: &str = "recent.toml";

/// How many packages keep their last step.
const KEEP: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Recent {
    /// The project folder that was open when the window closed; `None` after it was
    /// closed on purpose.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub open: Option<PathBuf>,
    /// The step each package was left on, the most recent last.
    pub steps: Vec<RecentStep>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentStep {
    pub project_dir: PathBuf,
    pub step: String,
}

impl Recent {
    /// The file in `dir`; nothing when it is missing or cannot be read.
    pub fn load(dir: &Path) -> Self {
        let path = dir.join(FILE);
        if path.is_file() {
            read_toml(&path).unwrap_or_default()
        } else {
            Self::default()
        }
    }

    pub fn save(&self, dir: &Path) -> Result<()> {
        write_toml(
            &dir.join(FILE),
            self,
            "# adtwrap: the package the window had open and the step each was left on.",
        )
    }

    /// The step `project_dir` was left on.
    pub fn step(&self, project_dir: &Path) -> Option<&str> {
        self.steps
            .iter()
            .rev()
            .find(|s| same(&s.project_dir, project_dir))
            .map(|s| s.step.as_str())
    }

    /// Notes the step `project_dir` is on, as the most recent.
    pub fn set_step(&mut self, project_dir: &Path, step: &str) {
        self.steps.retain(|s| !same(&s.project_dir, project_dir));
        self.steps.push(RecentStep {
            project_dir: project_dir.into(),
            step: step.into(),
        });
        if self.steps.len() > KEEP {
            let extra = self.steps.len() - KEEP;
            self.steps.drain(..extra);
        }
    }
}

/// Windows paths compare without regard to case.
fn same(a: &Path, b: &Path) -> bool {
    a.to_string_lossy()
        .eq_ignore_ascii_case(&b.to_string_lossy())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_round_trip_and_stay_bounded() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(Recent::load(dir.path()), Recent::default());
        let mut r = Recent {
            open: Some(PathBuf::from(r"D:\P\Igor Pavlov\7-Zip\24.09\Project")),
            ..Default::default()
        };
        r.set_step(
            Path::new(r"D:\P\Igor Pavlov\7-Zip\24.09\Project"),
            "detection",
        );
        r.set_step(Path::new(r"d:\p\igor pavlov\7-zip\24.09\project"), "test");
        assert_eq!(r.steps.len(), 1);
        r.save(dir.path()).unwrap();
        let back = Recent::load(dir.path());
        assert_eq!(back, r);
        assert_eq!(
            back.step(Path::new(r"D:\P\Igor Pavlov\7-Zip\24.09\Project")),
            Some("test")
        );
        for i in 0..KEEP + 5 {
            r.set_step(Path::new(&format!(r"D:\P\{i}")), "general");
        }
        assert_eq!(r.steps.len(), KEEP);
        assert_eq!(r.steps.last().unwrap().project_dir, Path::new(r"D:\P\104"));
    }

    #[test]
    fn a_broken_file_is_nothing() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(FILE), "open = [").unwrap();
        assert_eq!(Recent::load(dir.path()), Recent::default());
    }
}
