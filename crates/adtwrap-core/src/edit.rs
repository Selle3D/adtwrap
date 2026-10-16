//! In-place edits of `adtwrap.toml` that keep comments and layout.
//!
//! Every edit goes through [`Editor`], which re-parses the result as a [`Project`] before
//! writing, so an edit can never leave a project file the loader rejects.

use std::path::{Path, PathBuf};

use serde::Serialize;
use toml_edit::{ArrayOfTables, DocumentMut, Item, Table, Value};

use crate::{Error, Result, parse};
use adtwrap_types::Project;

pub struct Editor {
    path: PathBuf,
    doc: DocumentMut,
}

impl Editor {
    pub fn open(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path).map_err(|source| Error::Read {
            path: path.into(),
            source,
        })?;
        Self::from_str(path, &text)
    }

    pub fn from_str(path: &Path, text: &str) -> Result<Self> {
        let doc = text.parse::<DocumentMut>().map_err(|e| Error::Parse {
            path: path.into(),
            message: e.to_string(),
        })?;
        Ok(Self {
            path: path.into(),
            doc,
        })
    }

    fn err(&self, message: impl Into<String>) -> Error {
        Error::Edit {
            path: self.path.clone(),
            message: message.into(),
        }
    }

    /// Sets the value at a dotted key path such as `["app", "version"]` or
    /// `["config", "Toolkit", "CompanyName"]`, creating tables on the way. `None` removes
    /// the key, which means "use the default".
    pub fn set<T: Serialize>(&mut self, keys: &[&str], value: Option<&T>) -> Result<()> {
        let (last, parents) = keys
            .split_last()
            .ok_or_else(|| self.err("empty key path"))?;
        let mut table = self.doc.as_table_mut();
        for key in parents {
            if !table.contains_key(key) {
                let mut t = Table::new();
                t.set_implicit(true);
                table.insert(key, Item::Table(t));
            }
            table = table
                .get_mut(key)
                .and_then(Item::as_table_mut)
                .ok_or_else(|| Error::Edit {
                    path: self.path.clone(),
                    message: format!("`{key}` is not a table"),
                })?;
        }
        match value {
            None => {
                table.remove(last);
            }
            Some(v) => {
                let path = self.path.clone();
                let value = to_value(v).map_err(|message| Error::Edit { path, message })?;
                match table.get_mut(last).and_then(Item::as_value_mut) {
                    // Keep the comment and spacing around an existing value.
                    Some(existing) => {
                        let decor = existing.decor().clone();
                        *existing = value;
                        *existing.decor_mut() = decor;
                    }
                    None => {
                        table.insert(last, Item::Value(value));
                    }
                }
            }
        }
        Ok(())
    }

    /// Appends `[[array]]` built from `item`.
    pub fn push<T: Serialize>(&mut self, array: &str, item: &T) -> Result<usize> {
        let table = to_table(item).map_err(|m| self.err(m))?;
        let aot = self.array_mut(array, true)?;
        aot.push(table);
        Ok(aot.len() - 1)
    }

    /// Replaces entry `index` of `[[array]]`, keeping the comment written above it.
    pub fn replace<T: Serialize>(&mut self, array: &str, index: usize, item: &T) -> Result<()> {
        let mut table = to_table(item).map_err(|m| self.err(m))?;
        let aot = self.array_mut(array, false)?;
        let old = aot.get_mut(index).ok_or_else(|| Error::Edit {
            path: PathBuf::new(),
            message: format!("no {array}[{index}]"),
        })?;
        *table.decor_mut() = old.decor().clone();
        *old = table;
        Ok(())
    }

    pub fn remove(&mut self, array: &str, index: usize) -> Result<()> {
        let aot = self.array_mut(array, false)?;
        if index >= aot.len() {
            return Err(Error::Edit {
                path: PathBuf::new(),
                message: format!("no {array}[{index}]"),
            });
        }
        aot.remove(index);
        if aot.is_empty() {
            self.doc.remove(array);
        }
        Ok(())
    }

    /// Moves entry `from` of `[[array]]` to position `to`.
    pub fn reorder(&mut self, array: &str, from: usize, to: usize) -> Result<()> {
        let aot = self.array_mut(array, false)?;
        if from >= aot.len() || to >= aot.len() {
            return Err(Error::Edit {
                path: PathBuf::new(),
                message: format!("{array} has {} entries", aot.len()),
            });
        }
        let mut tables: Vec<Table> = aot.iter().cloned().collect();
        let t = tables.remove(from);
        tables.insert(to, t);
        aot.clear();
        for t in tables {
            aot.push(t);
        }
        Ok(())
    }

    fn array_mut(&mut self, array: &str, create: bool) -> Result<&mut ArrayOfTables> {
        if create && !self.doc.contains_key(array) {
            self.doc
                .insert(array, Item::ArrayOfTables(ArrayOfTables::new()));
        }
        let path = self.path.clone();
        self.doc
            .get_mut(array)
            .and_then(Item::as_array_of_tables_mut)
            .ok_or(Error::Edit {
                path,
                message: format!("no [[{array}]] entries"),
            })
    }

    /// The edited text, checked to still be a valid project.
    pub fn finish(&self) -> Result<(String, Project)> {
        let text = self.doc.to_string();
        let project = parse(&self.path, &text)?;
        Ok((text, project))
    }

    /// Validates and writes the file.
    pub fn save(&self) -> Result<Project> {
        let (text, project) = self.finish()?;
        std::fs::write(&self.path, text).map_err(|source| Error::Write {
            path: self.path.clone(),
            source,
        })?;
        Ok(project)
    }
}

/// Converts any serialisable value into a `toml_edit` value via its TOML text.
fn to_value<T: Serialize>(v: &T) -> std::result::Result<Value, String> {
    #[derive(Serialize)]
    struct Wrap<'a, T: Serialize> {
        v: &'a T,
    }
    let text = toml::to_string(&Wrap { v }).map_err(|e| e.to_string())?;
    let doc = text.parse::<DocumentMut>().map_err(|e| e.to_string())?;
    match doc.get("v") {
        Some(Item::Value(v)) => {
            let mut v = v.clone();
            v.decor_mut().clear();
            Ok(v)
        }
        Some(Item::Table(t)) => Ok(Value::InlineTable(t.clone().into_inline_table())),
        _ => Err("value cannot be written to TOML".into()),
    }
}

fn to_table<T: Serialize>(item: &T) -> std::result::Result<Table, String> {
    let text = toml::to_string(item).map_err(|e| e.to_string())?;
    let doc = text.parse::<DocumentMut>().map_err(|e| e.to_string())?;
    let mut table = doc.as_table().clone();
    table.decor_mut().clear();
    // Sub-tables of an entry are written as dotted keys (`params.Action = "Install"`) inside
    // the entry. A `[install.params]` header would carry a position from the scratch
    // document and could end up rendered away from its entry.
    for (_, item) in table.iter_mut() {
        if let Item::Table(t) = item {
            t.set_dotted(true);
        }
    }
    Ok(table)
}

#[cfg(test)]
mod tests {
    use super::*;
    use adtwrap_types::{Action, DetectionRule, Phase, VersionOp};

    const SRC: &str = r#"# my project
[app]
vendor = "Igor Pavlov"  # from the MSI
name = "7-Zip"
version = "24.09"

# Install the MSI.
[[install]]
command = "Start-ADTMsiProcess"

[install.params]
Action = "Install"
FilePath = "7z.msi"
"#;

    fn ed() -> Editor {
        Editor::from_str(Path::new("adtwrap.toml"), SRC).unwrap()
    }

    #[test]
    fn set_keeps_comments() {
        let mut e = ed();
        e.set(&["app", "vendor"], Some(&"Igor Pavlov Ltd")).unwrap();
        let (text, p) = e.finish().unwrap();
        assert!(
            text.contains(r#"vendor = "Igor Pavlov Ltd"  # from the MSI"#),
            "{text}"
        );
        assert!(text.starts_with("# my project"));
        assert_eq!(p.app.vendor, "Igor Pavlov Ltd");
    }

    #[test]
    fn set_creates_nested_tables_and_none_removes() {
        let mut e = ed();
        e.set(&["config", "Toolkit", "CompanyName"], Some(&"Contoso"))
            .unwrap();
        e.set(&["deployment", "require_admin"], Some(&false))
            .unwrap();
        let (_, p) = e.finish().unwrap();
        assert_eq!(p.config["Toolkit"]["CompanyName"].as_str(), Some("Contoso"));
        assert!(!p.deployment.require_admin);
        e.set::<bool>(&["deployment", "require_admin"], None)
            .unwrap();
        assert!(e.finish().unwrap().1.deployment.require_admin);
    }

    #[test]
    fn push_replace_remove_actions() {
        let mut e = ed();
        let i = e
            .push(
                "install",
                &Action::command(Phase::Post, "Start-ADTProcess", "Licence")
                    .with("FilePath", "lic.exe"),
            )
            .unwrap();
        assert_eq!(i, 1);
        let (_, p) = e.finish().unwrap();
        assert_eq!(p.install[1].params["FilePath"].as_str(), Some("lic.exe"));

        e.replace(
            "install",
            0,
            &Action::command(Phase::Main, "Start-ADTMsiProcess", "Install the MSI")
                .with("Action", "Install")
                .with("FilePath", "8z.msi"),
        )
        .unwrap();
        let (text, p) = e.finish().unwrap();
        assert!(
            text.contains("# Install the MSI.\n[[install]]"),
            "comment above the entry survives:\n{text}"
        );
        assert_eq!(p.install[0].params["FilePath"].as_str(), Some("8z.msi"));

        e.reorder("install", 1, 0).unwrap();
        assert_eq!(
            e.finish().unwrap().1.install[0].description.as_deref(),
            Some("Licence")
        );

        e.remove("install", 0).unwrap();
        e.remove("install", 0).unwrap();
        let (text, p) = e.finish().unwrap();
        assert!(p.install.is_empty());
        assert!(!text.contains("[[install]]"));
    }

    #[test]
    fn detection_rules_push() {
        let mut e = ed();
        e.push(
            "detection",
            &DetectionRule::Msi {
                product_code: "{X}".into(),
                version: Some("1".into()),
                op: VersionOp::Equals,
            },
        )
        .unwrap();
        let (text, p) = e.finish().unwrap();
        assert!(text.contains("type = \"msi\""));
        assert_eq!(p.detection.len(), 1);
    }

    #[test]
    fn invalid_edit_is_refused() {
        let mut e = ed();
        e.set(&["app", "arch"], Some(&"sparc")).unwrap();
        assert!(e.finish().is_err());
    }
}
