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
        // A table made here goes after every table there is, not where the first table of
        // the file is.
        let mut next = last_position(self.doc.as_table()) + 1;
        let mut table = self.doc.as_table_mut();
        for key in parents {
            if !table.contains_key(key) {
                let mut t = Table::new();
                t.set_implicit(true);
                t.set_position(Some(next));
                next += 1;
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
                // A list of tables, such as `per_user.registry`, as `[[per_user.registry]]`.
                if let Some(mut aot) = to_tables(v) {
                    // Where the list was, else after everything.
                    let old: Vec<Option<isize>> = table
                        .get(last)
                        .and_then(Item::as_array_of_tables)
                        .map(|a| a.iter().map(Table::position).collect())
                        .unwrap_or_default();
                    for (i, t) in aot.iter_mut().enumerate() {
                        let at = old.get(i).or(old.last()).copied().flatten();
                        t.set_position(Some(at.unwrap_or(next + i as isize)));
                    }
                    table.insert(last, Item::ArrayOfTables(aot));
                    return Ok(());
                }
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

    /// Appends `[[array]]` built from `item`, after the last entry there is.
    pub fn push<T: Serialize>(&mut self, array: &str, item: &T) -> Result<usize> {
        let len = self
            .doc
            .get(array)
            .and_then(Item::as_array_of_tables)
            .map_or(0, ArrayOfTables::len);
        self.insert(array, len, item)?;
        Ok(len)
    }

    /// Puts `[[array]]` built from `item` in at `index`: in the file before the entry now
    /// there, or after the last entry, or after everything for a new list. The tables below
    /// move down one.
    pub fn insert<T: Serialize>(&mut self, array: &str, index: usize, item: &T) -> Result<()> {
        let mut table = to_table(item).map_err(|m| self.err(m))?;
        let end = last_position(self.doc.as_table()) + 1;
        let aot = self.array_mut(array, true)?;
        if index > aot.len() {
            return Err(Error::Edit {
                path: PathBuf::new(),
                message: format!("{array} has {} entries", aot.len()),
            });
        }
        let at = match (
            aot.get(index),
            index.checked_sub(1).and_then(|i| aot.get(i)),
        ) {
            (Some(next), _) => first_position(next),
            (None, Some(last)) => Some(last_position(last) + 1),
            (None, None) => None,
        }
        .unwrap_or(end);
        shift(self.doc.as_table_mut(), at);
        table.set_position(Some(at));
        let aot = self.array_mut(array, false)?;
        let mut tables: Vec<Table> = aot.iter().cloned().collect();
        tables.insert(index, table);
        *aot = tables.into_iter().collect();
        Ok(())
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
        table.set_position(old.position());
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

    /// Moves entry `from` of `[[array]]` to position `to`, in the file too: the entries
    /// take the places the list had, in their new order, with their sub-tables and comments.
    pub fn reorder(&mut self, array: &str, from: usize, to: usize) -> Result<()> {
        let aot = self.array_mut(array, false)?;
        if from >= aot.len() || to >= aot.len() {
            return Err(Error::Edit {
                path: PathBuf::new(),
                message: format!("{array} has {} entries", aot.len()),
            });
        }
        let mut tables: Vec<Table> = aot.iter().cloned().collect();
        let mut slots: Vec<isize> = tables.iter().flat_map(positions).collect();
        slots.sort_unstable();
        let t = tables.remove(from);
        tables.insert(to, t);
        let mut slots = slots.into_iter();
        for t in &mut tables {
            let mut own = positions(t);
            own.sort_unstable();
            let map: Vec<(isize, isize)> = own.into_iter().zip(slots.by_ref()).collect();
            renumber(t, &map);
        }
        *aot = tables.into_iter().collect();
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
        crate::write_atomic(&self.path, text.as_bytes()).map_err(|source| Error::Write {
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

/// The highest position of a table header in `table` and below it; -1 with none.
fn last_position(table: &Table) -> isize {
    let mut last = table.position().unwrap_or(-1);
    for (_, item) in table.iter() {
        match item {
            Item::Table(t) => last = last.max(last_position(t)),
            Item::ArrayOfTables(a) => {
                for t in a.iter() {
                    last = last.max(last_position(t));
                }
            }
            _ => {}
        }
    }
    last
}

/// The positions of the table headers of `table` and below it.
fn positions(table: &Table) -> Vec<isize> {
    let mut out: Vec<isize> = table.position().into_iter().collect();
    for (_, item) in table.iter() {
        match item {
            Item::Table(t) => out.extend(positions(t)),
            Item::ArrayOfTables(a) => out.extend(a.iter().flat_map(positions)),
            _ => {}
        }
    }
    out
}

/// The lowest position of a table header in `table` and below it.
fn first_position(table: &Table) -> Option<isize> {
    positions(table).into_iter().min()
}

/// Every table header below `table` at `from` or later moves down one.
fn shift(table: &mut Table, from: isize) {
    for (_, item) in table.iter_mut() {
        let one = |t: &mut Table| {
            if let Some(p) = t.position().filter(|p| *p >= from) {
                t.set_position(Some(p + 1));
            }
            shift(t, from);
        };
        match item {
            Item::Table(t) => one(t),
            Item::ArrayOfTables(a) => a.iter_mut().for_each(one),
            _ => {}
        }
    }
}

/// Gives the table headers of `table` and below it the positions `map` has for them.
fn renumber(table: &mut Table, map: &[(isize, isize)]) {
    if let Some(p) = table.position()
        && let Some((_, new)) = map.iter().find(|(old, _)| *old == p)
    {
        table.set_position(Some(*new));
    }
    for (_, item) in table.iter_mut() {
        match item {
            Item::Table(t) => renumber(t, map),
            Item::ArrayOfTables(a) => a.iter_mut().for_each(|t| renumber(t, map)),
            _ => {}
        }
    }
}

/// `v` as an array of tables, when TOML writes it as one.
fn to_tables<T: Serialize>(v: &T) -> Option<ArrayOfTables> {
    #[derive(Serialize)]
    struct Wrap<'a, T: Serialize> {
        v: &'a T,
    }
    let text = toml::to_string(&Wrap { v }).ok()?;
    let doc = text.parse::<DocumentMut>().ok()?;
    let Some(Item::ArrayOfTables(aot)) = doc.get("v") else {
        return None;
    };
    let mut out = ArrayOfTables::new();
    for t in aot.iter() {
        let mut t = t.clone();
        t.decor_mut().clear();
        for (_, item) in t.iter_mut() {
            if let Item::Table(sub) = item {
                sub.set_dotted(true);
            }
        }
        follow_parent(&mut t);
        out.push(t);
    }
    Some(out)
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
    follow_parent(&mut table);
    Ok(table)
}

/// A list of tables inside an entry, such as a variant's `[[variants.detection]]`, loses
/// the places it had in the scratch document: a header without a place is written right
/// after the one before it, so the list stays under its entry wherever that goes.
fn follow_parent(table: &mut Table) {
    for (_, item) in table.iter_mut() {
        match item {
            Item::ArrayOfTables(a) => {
                for t in a.iter_mut() {
                    t.set_position(None);
                    t.decor_mut().clear();
                    // Its own tables, such as a rule's `check`, go inside it as dotted keys:
                    // a header of their own would keep its place in the scratch document.
                    for (_, sub) in t.iter_mut() {
                        if let Item::Table(s) = sub {
                            s.set_dotted(true);
                        }
                    }
                    follow_parent(t);
                }
            }
            Item::Table(t) => follow_parent(t),
            _ => {}
        }
    }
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
    fn lists_of_tables_are_written_as_tables() {
        let mut e = ed();
        let values = vec![adtwrap_types::PerUserValue {
            key: r"Software\7-Zip".into(),
            name: "Theme".into(),
            value: Some("Dark".into()),
            ..Default::default()
        }];
        e.set(&["per_user", "registry"], Some(&values)).unwrap();
        e.set(&["per_user", "cleanup_on_uninstall"], Some(&false))
            .unwrap();
        let (text, p) = e.finish().unwrap();
        assert!(text.contains("[[per_user.registry]]"), "{text}");
        // After what the file had, with its parent table before it.
        let at = |s: &str| text.find(s).unwrap_or_else(|| panic!("{s} in {text}"));
        assert!(at("[app]") < at("[per_user]"), "{text}");
        assert!(at("[per_user]") < at("[[per_user.registry]]"), "{text}");
        // A table added later goes after them, and a list rewritten stays where it was.
        e.set(&["per_user", "installer", "file"], Some(&"UserSetup.exe"))
            .unwrap();
        e.set(&["per_user", "registry"], Some(&values)).unwrap();
        let (text, _) = e.finish().unwrap();
        let at = |s: &str| text.find(s).unwrap_or_else(|| panic!("{s} in {text}"));
        assert!(
            at("[[per_user.registry]]") < at("[per_user.installer]"),
            "{text}"
        );
        assert!(at("[app]") < at("[[per_user.registry]]"), "{text}");
        assert_eq!(p.per_user.registry, values);
        assert!(!p.per_user.cleanup_on_uninstall);
        // And back to none.
        e.set(
            &["per_user", "registry"],
            Some(&Vec::<adtwrap_types::PerUserValue>::new()),
        )
        .unwrap();
        let (_, p) = e.finish().unwrap();
        assert!(p.per_user.registry.is_empty());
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
        // Both entries stay below the tables before them.
        let first = text.find("[[install]]").unwrap();
        assert!(text.find("[app]").unwrap() < first, "{text}");
        assert!(text[first..].contains("Licence"), "{text}");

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

    const LISTS: &str = r#"[app]
vendor = "V"
name = "N"
version = "1"

# First.
[[install]]
command = "A"

[install.params]
X = "1"

# Second.
[[install]]
command = "B"

[install.params]
Y = "2"

[[uninstall]]
command = "U"

[behaviour]
show_welcome = true
"#;

    fn order(text: &str, items: &[&str]) {
        let at: Vec<usize> = items
            .iter()
            .map(|s| text.find(s).unwrap_or_else(|| panic!("{s} in {text}")))
            .collect();
        assert!(at.is_sorted(), "{items:?} in\n{text}");
    }

    #[test]
    fn new_entries_go_after_the_last_of_their_list() {
        let mut e = Editor::from_str(Path::new("adtwrap.toml"), LISTS).unwrap();
        e.push(
            "install",
            &Action::command(Phase::Post, "C", "c").with("Z", "3"),
        )
        .unwrap();
        e.push("uninstall", &Action::command(Phase::Post, "V", "v"))
            .unwrap();
        e.push("repair", &Action::command(Phase::Post, "R", "r"))
            .unwrap();
        let (text, p) = e.finish().unwrap();
        order(
            &text,
            &[
                "# First.",
                "command = \"A\"",
                "X = ",
                "# Second.",
                "command = \"B\"",
                "Y = ",
                "command = \"C\"",
                "Z = ",
                "command = \"U\"",
                "command = \"V\"",
                "[behaviour]",
                "command = \"R\"",
            ],
        );
        assert_eq!(p.install[2].command.as_deref(), Some("C"));
        assert_eq!(p.uninstall[1].command.as_deref(), Some("V"));

        // In the middle: before the entry that was there.
        e.insert("install", 1, &Action::command(Phase::Post, "M", "m"))
            .unwrap();
        let (text, p) = e.finish().unwrap();
        order(
            &text,
            &["X = ", "command = \"M\"", "# Second.", "command = \"B\""],
        );
        assert_eq!(p.install[1].command.as_deref(), Some("M"));
        assert!(e.insert("install", 9, &Action::default()).is_err());
    }

    #[test]
    fn reorder_moves_the_entry_in_the_file() {
        let mut e = Editor::from_str(Path::new("adtwrap.toml"), LISTS).unwrap();
        e.reorder("install", 0, 1).unwrap();
        let (text, p) = e.finish().unwrap();
        order(
            &text,
            &[
                "[app]",
                "# Second.",
                "command = \"B\"",
                "Y = ",
                "# First.",
                "command = \"A\"",
                "X = ",
                "[[uninstall]]",
            ],
        );
        assert_eq!(p.install[0].command.as_deref(), Some("B"));
        assert_eq!(p.install[0].params["Y"].as_str(), Some("2"));
        assert_eq!(p.install[1].params["X"].as_str(), Some("1"));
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
    fn lists_inside_entries_stay_under_their_entry() {
        use adtwrap_types::{Variant, VariantArch};
        let rule = |c: &str| DetectionRule::Msi {
            product_code: c.into(),
            version: None,
            op: VersionOp::GreaterThanOrEqual,
        };
        let v = |n: &str, c: &str| Variant {
            name: n.into(),
            arch: Some(VariantArch::X64),
            detection: vec![rule(c)],
            ..Default::default()
        };
        let mut e = Editor::from_str(Path::new("adtwrap.toml"), LISTS).unwrap();
        e.push("variants", &v("a", "{A}")).unwrap();
        e.push("variants", &v("b", "{B}")).unwrap();
        let (text, _) = e.finish().unwrap();
        // Read back and edited again, as the window does.
        let mut e = Editor::from_str(Path::new("adtwrap.toml"), &text).unwrap();
        e.replace("variants", 0, &v("a2", "{A2}")).unwrap();
        e.set(&["variants"], Some(&vec![v("x", "{X}"), v("y", "{Y}")]))
            .unwrap();
        let (text, p) = e.finish().unwrap();
        order(&text, &["name = \"x\"", "{X}", "name = \"y\"", "{Y}"]);
        assert_eq!(p.variants[1].detection, vec![rule("{Y}")]);
        let mut e = Editor::from_str(Path::new("adtwrap.toml"), &text).unwrap();
        e.replace("variants", 0, &v("z", "{Z}")).unwrap();
        e.insert("variants", 1, &v("m", "{M}")).unwrap();
        let (text, p) = e.finish().unwrap();
        order(
            &text,
            &[
                "name = \"z\"",
                "{Z}",
                "name = \"m\"",
                "{M}",
                "name = \"y\"",
                "{Y}",
            ],
        );
        assert_eq!(p.variants.len(), 3);
    }

    /// An entry with several tables in its own list, added where the file has none yet. A
    /// version check is a table of its own (`check.version`), which must stay in its rule.
    #[test]
    fn an_entry_with_several_rules_is_added_whole() {
        use adtwrap_types::{FileCheck, Prerequisite};
        let dll = |f: &str| DetectionRule::File {
            path: r"%SystemRoot%\System32".into(),
            file: f.into(),
            check: FileCheck::Version(VersionOp::GreaterThanOrEqual),
            value: Some("14.44.35211.0".into()),
            wow6432: false,
        };
        let pre = |n: &str| Prerequisite {
            name: n.into(),
            file: format!(r"Prereqs\{n}.exe"),
            detection: vec![dll("a.dll"), dll("b.dll")],
            ..Default::default()
        };
        // A file as adtwrap writes it, with lists of tables of its own in [source].
        let src = r#"schema = 1

[app]
vendor = "V"
name = "N"
version = "1"

[source]
file = "a.msi"

[[source.shortcuts]]
name = "A"
location = "Start menu"
target = "a.exe"

[source.properties]
ALLUSERS = "2"

[[install]]
command = "A"

[install.params]
X = "1"

[[detection]]
type = "msi"
product_code = "{A}"
"#;
        for doc in [LISTS, src] {
            let mut e = Editor::from_str(Path::new("adtwrap.toml"), doc).unwrap();
            e.push("prerequisites", &pre("one")).unwrap();
            let text = e.doc.to_string();
            let (_, p) = e.finish().unwrap_or_else(|err| panic!("{err}\n{text}"));
            assert_eq!(p.prerequisites, vec![pre("one")], "{text}");
            let mut e = Editor::from_str(Path::new("adtwrap.toml"), &text).unwrap();
            e.push("prerequisites", &pre("two")).unwrap();
            let text = e.doc.to_string();
            let (_, p) = e.finish().unwrap_or_else(|err| panic!("{err}\n{text}"));
            assert_eq!(p.prerequisites, vec![pre("one"), pre("two")], "{text}");
            let two = text.find("\"two\"").unwrap();
            assert!(text[two..].contains("b.dll"), "{text}");
        }
    }

    #[test]
    fn invalid_edit_is_refused() {
        let mut e = ed();
        e.set(&["app", "arch"], Some(&"sparc")).unwrap();
        assert!(e.finish().is_err());
    }
}
