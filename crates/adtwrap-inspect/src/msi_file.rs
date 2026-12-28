//! MSI: summary information, the Property table, the File table and the Icon table.

use std::cell::Cell;
use std::collections::HashMap;
use std::path::Path;

use msi::{Package, Row, Rows, Select};

use crate::{InstallerInfo, framework, icon};

/// Most the rows read from an MSI's tables may hold together. A string is stored once however
/// many rows name it, so a small file can hold rows without end; the tables of the largest
/// suites are a tenth of this.
const MAX_ROWS: u64 = 256 << 20;
/// The longest name, key or command taken from a row; Windows Installer's own are shorter.
const MAX_CELL: usize = 2000;
/// Most shortcuts and file types that are listed.
const MAX_LISTED: usize = 2000;

/// What is left of [`MAX_ROWS`] for one MSI; `None` once a table held more.
struct Budget(Cell<Option<u64>>);

impl Budget {
    fn new(max: u64) -> Self {
        Self(Cell::new(Some(max)))
    }

    /// `rows` until the budget is used up.
    fn rows<'a>(&'a self, rows: Rows<'a>) -> impl Iterator<Item = Row> + 'a {
        rows.take_while(|r| {
            let size: usize = (0..r.len())
                .map(|i| 32 + r[i].as_str().map_or(0, str::len))
                .sum();
            self.0
                .set(self.0.get().and_then(|left| left.checked_sub(size as u64)));
            self.0.get().is_some()
        })
    }

    fn check(&self) -> Result<(), String> {
        self.0
            .get()
            .map(drop)
            .ok_or_else(|| "its tables hold far more than those of an installer".into())
    }
}

/// The text of a cell, no longer than [`MAX_CELL`].
fn cell(v: &msi::Value) -> String {
    let s = v.as_str().unwrap_or_default();
    s.chars().take(MAX_CELL).collect()
}

pub fn read(path: &Path, info: &mut InstallerInfo) -> Result<(), String> {
    read_within(path, info, &Budget::new(MAX_ROWS))
}

fn read_within(path: &Path, info: &mut InstallerInfo, budget: &Budget) -> Result<(), String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut pkg = Package::open(file).map_err(|e| e.to_string())?;

    let template = pkg.summary_info().arch().map(str::to_string);
    info.arch = template.as_deref().map(arch_from_template);
    info.template = pkg.summary_info().arch().map(|a| {
        let langs: Vec<String> = pkg
            .summary_info()
            .languages()
            .iter()
            .map(|l| l.code().to_string())
            .collect();
        if langs.is_empty() {
            a.to_string()
        } else {
            format!("{a};{}", langs.join(","))
        }
    });
    info.framework = Some(&framework::WINDOWS_INSTALLER);

    let props = properties(&mut pkg, budget)?;
    let get = |k: &str| props.get(k).filter(|v| !v.trim().is_empty()).cloned();
    info.product_name = get("ProductName");
    info.product_version = get("ProductVersion");
    info.manufacturer = get("Manufacturer");
    info.product_code = get("ProductCode").map(|c| c.to_uppercase());
    info.upgrade_code = get("UpgradeCode").map(|c| c.to_uppercase());

    if pkg.has_table("File") {
        let rows = pkg
            .select_rows(Select::table("File").columns(&["FileName"]))
            .map_err(|e| e.to_string())?;
        let mut exes: Vec<String> = budget
            .rows(rows)
            .filter_map(|row| row[0].as_str().map(long_name))
            .filter(|n| n.to_ascii_lowercase().ends_with(".exe"))
            .collect();
        exes.sort_by_key(|n| n.to_ascii_lowercase());
        exes.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        info.executables = exes;
    }

    info.properties = public_properties(&props);
    if !matches!(get("ALLUSERS").as_deref(), Some("1" | "2")) {
        info.notes.push(
            "The MSI does not set ALLUSERS to 1 or 2, so it installs for the user who runs \
             it: in the system context that is SYSTEM. ALLUSERS=1 installs it for all users."
                .into(),
        );
    }
    info.shortcuts = shortcuts(&mut pkg, get("DISABLEADVTSHORTCUTS").is_some(), budget);
    shortcut_notes(info);
    info.file_types = file_types(&mut pkg, budget);
    budget.check()?;
    file_type_notes(info);

    // The ARP icon names a row in the Icon table; its binary lives in stream `Icon.<name>`.
    let icon_name = get("ARPPRODUCTICON").or_else(|| first_icon(&mut pkg));
    if let Some(name) = icon_name {
        let stream = format!("Icon.{name}");
        if let Ok(reader) = pkg.read_stream(&stream)
            && let Ok(bytes) = crate::read_limited(reader, crate::MAX_ICON)
            && let Some(png) = icon::from_ico_or_exe(&bytes)
        {
            info.icon_png = Some(png);
            info.icon_source = Some(if props.contains_key("ARPPRODUCTICON") {
                "MSI Icon table (ARPPRODUCTICON)".into()
            } else {
                format!("MSI Icon table ({name})")
            });
        }
    }

    // No Icon table entry (7-Zip, for one): take the icon of the program the MSI installs,
    // read out of its embedded cabinet.
    if info.icon_png.is_none()
        && let Some((name, png)) = program_icon(&mut pkg, info.product_name.as_deref(), budget)
    {
        info.icon_png = Some(png);
        info.icon_source = Some(format!("{name} in the MSI"));
    }
    budget.check()
}

/// The installed program most likely to be "the app": one with a shortcut, then one whose
/// name looks like the product, then the largest. Its icon is read from the copy inside the
/// MSI's embedded cabinet.
fn program_icon<F: std::io::Read + std::io::Seek>(
    pkg: &mut Package<F>,
    product: Option<&str>,
    budget: &Budget,
) -> Option<(String, Vec<u8>)> {
    if !pkg.has_table("File") {
        return None;
    }
    // (file key, long name, component, size)
    let files: Vec<(String, String, String, i64)> = budget
        .rows(
            pkg.select_rows(Select::table("File").columns(&[
                "File",
                "FileName",
                "Component_",
                "FileSize",
            ]))
            .ok()?,
        )
        .filter_map(|r| {
            let name = long_name(r[1].as_str()?);
            name.to_ascii_lowercase().ends_with(".exe").then(|| {
                (
                    r[0].as_str().unwrap_or_default().to_string(),
                    name,
                    r[2].as_str().unwrap_or_default().to_string(),
                    r[3].as_int().map_or(0, i64::from),
                )
            })
        })
        .collect();
    if files.is_empty() {
        return None;
    }
    let shortcuts: Vec<String> = if pkg.has_table("Shortcut") {
        pkg.select_rows(Select::table("Shortcut").columns(&["Component_"]))
            .ok()
            .map(|rows| {
                budget
                    .rows(rows)
                    .filter_map(|r| r[0].as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let product = product.unwrap_or_default().to_ascii_lowercase();
    let product_word: String = product
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect();
    let looks_like_product = |name: &str| {
        let n: String = name
            .to_ascii_lowercase()
            .trim_end_matches(".exe")
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect();
        !product_word.is_empty() && (n.contains(&product_word) || product_word.contains(&n))
    };
    let mut ranked = files;
    ranked.sort_by_key(|(_, name, comp, size)| {
        (
            std::cmp::Reverse(shortcuts.contains(comp)),
            std::cmp::Reverse(looks_like_product(name)),
            std::cmp::Reverse(*size),
        )
    });

    // Embedded cabinets are Media rows whose Cabinet starts with `#`.
    let cabinets: Vec<String> = budget
        .rows(
            pkg.select_rows(Select::table("Media").columns(&["Cabinet"]))
                .ok()?,
        )
        .filter_map(|r| {
            r[0].as_str()
                .and_then(|c| c.strip_prefix('#'))
                .map(str::to_string)
        })
        .collect();
    for cab_name in cabinets {
        let Ok(bytes) = crate::read_limited(pkg.read_stream(&cab_name).ok()?, crate::MAX_BLOB)
        else {
            continue;
        };
        let Ok(mut cab) = cab::Cabinet::new(std::io::Cursor::new(bytes)) else {
            continue;
        };
        for (key, name, _, _) in &ranked {
            let Ok(reader) = cab.read_file(key) else {
                continue;
            };
            if let Ok(exe) = crate::read_limited(reader, crate::MAX_BLOB)
                && let Some(png) = crate::exe::icon_png(&exe)
            {
                return Some((name.clone(), png));
            }
        }
    }
    None
}

/// Directory keys of the standard folders a shortcut is put in, and how they are shown.
const KNOWN_FOLDERS: &[(&str, &str)] = &[
    ("DesktopFolder", "Desktop"),
    ("ProgramMenuFolder", "Start menu"),
    ("StartMenuFolder", "Start menu (top level)"),
    ("StartupFolder", "Startup"),
    ("SendToFolder", "Send to"),
    ("ProgramFilesFolder", "Program Files (x86)"),
    ("ProgramFiles64Folder", "Program Files"),
    ("CommonFilesFolder", "Common Files (x86)"),
    ("CommonFiles64Folder", "Common Files"),
    ("AppDataFolder", "AppData"),
    ("LocalAppDataFolder", "LocalAppData"),
    ("CommonAppDataFolder", "ProgramData"),
    ("WindowsFolder", "Windows"),
    ("SystemFolder", "System32"),
];

/// The shortcuts in the Shortcut table. A target without `[` names a feature: the shortcut
/// is advertised, unless `DISABLEADVTSHORTCUTS` is set in the MSI itself.
fn shortcuts<F: std::io::Read + std::io::Seek>(
    pkg: &mut Package<F>,
    advertising_disabled: bool,
    budget: &Budget,
) -> Vec<adtwrap_types::SourceShortcut> {
    if !pkg.has_table("Shortcut") {
        return Vec::new();
    }
    let Ok(rows) = pkg.select_rows(Select::table("Shortcut").columns(&[
        "Directory_",
        "Name",
        "Component_",
        "Target",
    ])) else {
        return Vec::new();
    };
    let rows: Vec<[String; 4]> = budget
        .rows(rows)
        .take(MAX_LISTED)
        .map(|r| std::array::from_fn(|i| cell(&r[i])))
        .collect();
    let dirs = table_map(
        pkg,
        "Directory",
        &["Directory", "Directory_Parent", "DefaultDir"],
        budget,
    );
    let files = table_map(pkg, "File", &["File", "FileName"], budget);
    let components = table_map(pkg, "Component", &["Component", "KeyPath"], budget);
    let file_name = |key: &str| files.get(key).map(|f| long_name(&f[0]));

    let mut out: Vec<adtwrap_types::SourceShortcut> = rows
        .into_iter()
        .map(|[dir, name, component, target]| {
            let feature = !target.contains('[');
            let target = if feature {
                components
                    .get(&component)
                    .and_then(|c| file_name(&c[0]))
                    .unwrap_or_else(|| format!("feature {target}"))
            } else {
                resolve_file_refs(&target, &file_name)
            };
            adtwrap_types::SourceShortcut {
                name: long_name(&name),
                location: location(&dir, &dirs),
                target,
                advertised: feature && !advertising_disabled,
            }
        })
        .collect();
    out.sort_by(|a, b| (&a.location, &a.name).cmp(&(&b.location, &b.name)));
    out
}

/// The file types the MSI registers: the Extension table (advertised), and default values
/// of `.ext` keys under HKEY_CLASSES_ROOT or `Software\Classes` in the Registry table.
fn file_types<F: std::io::Read + std::io::Seek>(
    pkg: &mut Package<F>,
    budget: &Budget,
) -> Vec<adtwrap_types::SourceFileType> {
    let files = table_map(pkg, "File", &["File", "FileName"], budget);
    let file_name = |key: &str| files.get(key).map(|f| long_name(&f[0]));
    let components = table_map(pkg, "Component", &["Component", "KeyPath"], budget);
    let mut out: Vec<adtwrap_types::SourceFileType> = Vec::new();

    if pkg.has_table("Extension")
        && let Ok(rows) = pkg.select_rows(Select::table("Extension").columns(&[
            "Extension",
            "Component_",
            "ProgId_",
        ]))
    {
        for r in budget.rows(rows).take(MAX_LISTED) {
            let ext = r[0].as_str().unwrap_or_default();
            if ext.is_empty() {
                continue;
            }
            let component = r[1].as_str().unwrap_or_default();
            out.push(adtwrap_types::SourceFileType {
                extension: format!(".{}", ext.trim_start_matches('.')),
                prog_id: r[2].as_str().unwrap_or_default().to_string(),
                opens_with: components
                    .get(component)
                    .and_then(|c| file_name(&c[0]))
                    .unwrap_or_default(),
                advertised: true,
            });
        }
    }

    if pkg.has_table("Registry")
        && let Ok(rows) =
            pkg.select_rows(Select::table("Registry").columns(&["Root", "Key", "Name", "Value"]))
    {
        // (key below the classes root, value name, value)
        let classes: Vec<(String, String, String)> = budget
            .rows(rows)
            .filter_map(|r| {
                let root = r[0].as_int()?;
                let key = r[1].as_str()?.to_string();
                let below = match root {
                    0 => Some(key.as_str()),
                    -1..=2 => {
                        let lower = key.to_ascii_lowercase();
                        lower
                            .strip_prefix("software\\classes\\")
                            .map(|_| &key["software\\classes\\".len()..])
                    }
                    _ => None,
                }?
                .to_string();
                Some((below, cell(&r[2]), cell(&r[3])))
            })
            .take(200_000)
            .collect();
        let default_of = |key: &str| {
            classes
                .iter()
                .find(|(k, n, _)| k.eq_ignore_ascii_case(key) && (n.is_empty() || n == "@"))
                .map(|(_, _, v)| v.clone())
        };
        for (key, name, value) in &classes {
            if out.len() >= MAX_LISTED {
                break;
            }
            if !key.starts_with('.') || key.contains('\\') || !(name.is_empty() || name == "@") {
                continue;
            }
            if out.iter().any(|f| f.extension.eq_ignore_ascii_case(key)) {
                continue;
            }
            let command = default_of(&format!("{value}\\shell\\open\\command")).unwrap_or_default();
            out.push(adtwrap_types::SourceFileType {
                extension: key.clone(),
                prog_id: value.clone(),
                opens_with: program_of(&resolve_file_refs(&command, &file_name)),
                advertised: false,
            });
        }
    }
    out.sort_by_key(|f| f.extension.to_ascii_lowercase());
    out.dedup_by(|a, b| a.extension.eq_ignore_ascii_case(&b.extension));
    out
}

/// The program in a command line: `"[INSTALLDIR]7zFM.exe" "%1"` gives `7zFM.exe`.
fn program_of(command: &str) -> String {
    let c = command.trim();
    let first = match c.strip_prefix('"') {
        Some(rest) => rest.split('"').next().unwrap_or_default(),
        None => c.split_whitespace().next().unwrap_or_default(),
    };
    // An unresolved file reference such as `[#app.exe]` is kept whole.
    let name = first.rsplit(['\\', ']']).next().unwrap_or_default();
    if name.is_empty() { first } else { name }.to_string()
}

/// A note about file types registered through the Extension table.
fn file_type_notes(info: &mut InstallerInfo) {
    let advertised: Vec<&str> = info
        .file_types
        .iter()
        .filter(|f| f.advertised)
        .map(|f| f.extension.as_str())
        .collect();
    if !advertised.is_empty() {
        info.notes.push(format!(
            "The MSI registers {} through its Extension table: opening such a file checks the \
             feature and can start a Windows Installer repair as the user.",
            advertised.join(", ")
        ));
    }
}

/// A table's rows keyed by their first column, the other columns as values.
fn table_map<F: std::io::Read + std::io::Seek>(
    pkg: &mut Package<F>,
    table: &str,
    columns: &[&str],
    budget: &Budget,
) -> HashMap<String, Vec<String>> {
    if !pkg.has_table(table) {
        return HashMap::new();
    }
    pkg.select_rows(Select::table(table).columns(columns))
        .map(|rows| {
            budget
                .rows(rows)
                .filter_map(|r| {
                    let key = r[0].as_str()?.to_string();
                    let rest = (1..columns.len()).map(|i| cell(&r[i])).collect();
                    Some((key, rest))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// `[#7zFM.exe]` and `[!key]` name a file by its File key; show the file's name instead.
fn resolve_file_refs(target: &str, file_name: &dyn Fn(&str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut rest = target;
    while let Some(start) = rest.find("[#").or_else(|| rest.find("[!")) {
        let Some(end) = rest[start..].find(']') else {
            break;
        };
        out.push_str(&rest[..start]);
        let key = &rest[start + 2..start + end];
        match file_name(key) {
            Some(name) => out.push_str(&name),
            None => out.push_str(&rest[start..=start + end]),
        }
        rest = &rest[start + end + 1..];
    }
    out.push_str(rest);
    out
}

/// A Directory key as a readable path: `Start menu\7-Zip`, `Desktop`, or
/// `[INSTALLDIR]` style when it does not reach a standard folder.
fn location(dir: &str, dirs: &HashMap<String, Vec<String>>) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut key = dir.to_string();
    for _ in 0..32 {
        if let Some((_, label)) = KNOWN_FOLDERS.iter().find(|(k, _)| *k == key) {
            parts.push((*label).to_string());
            break;
        }
        let Some(row) = dirs.get(&key) else {
            parts.push(format!("[{key}]"));
            break;
        };
        let (parent, default_dir) = (&row[0], &row[1]);
        let target = default_dir.split(':').next().unwrap_or_default();
        let name = long_name(target);
        if parent.is_empty() || *parent == key {
            parts.push(format!("[{key}]"));
            break;
        }
        if !name.is_empty() && name != "." {
            parts.push(name);
        }
        key = parent.clone();
    }
    parts.reverse();
    parts.join("\\")
}

/// Notes for the packager about advertised and desktop shortcuts.
fn shortcut_notes(info: &mut InstallerInfo) {
    let advertised: Vec<&str> = info
        .shortcuts
        .iter()
        .filter(|s| s.advertised)
        .map(|s| s.name.as_str())
        .collect();
    if !advertised.is_empty() {
        info.notes.push(format!(
            "{} advertised shortcut(s) ({}): starting one checks the feature and can start a \
             Windows Installer repair as the user. DISABLEADVTSHORTCUTS=1 makes them ordinary \
             shortcuts.",
            advertised.len(),
            advertised.join(", ")
        ));
    }
    let desktop: Vec<&str> = info
        .shortcuts
        .iter()
        .filter(|s| s.location == "Desktop")
        .map(|s| s.name.as_str())
        .collect();
    if !desktop.is_empty() {
        info.notes.push(format!(
            "The MSI puts {} on the public desktop. If the company does not want desktop \
             shortcuts, add the snippet \"Remove a public desktop shortcut\" after the install.",
            desktop.join(", ")
        ));
    }
}

/// The public properties: names without lower-case letters, which the command line can set.
fn public_properties(
    props: &HashMap<String, String>,
) -> std::collections::BTreeMap<String, String> {
    props
        .iter()
        .filter(|(k, _)| !k.is_empty() && !k.chars().any(|c| c.is_ascii_lowercase()))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

fn properties<F: std::io::Read + std::io::Seek>(
    pkg: &mut Package<F>,
    budget: &Budget,
) -> Result<HashMap<String, String>, String> {
    let rows = pkg
        .select_rows(Select::table("Property").columns(&["Property", "Value"]))
        .map_err(|e| e.to_string())?;
    let props = budget
        .rows(rows)
        .filter_map(|row| {
            Some((
                row[0].as_str()?.to_string(),
                row[1].as_str().unwrap_or_default().to_string(),
            ))
        })
        .collect();
    Ok(props)
}

fn first_icon<F: std::io::Read + std::io::Seek>(pkg: &mut Package<F>) -> Option<String> {
    if !pkg.has_table("Icon") {
        return None;
    }
    let mut rows = pkg
        .select_rows(Select::table("Icon").columns(&["Name"]))
        .ok()?;
    rows.next()
        .and_then(|row| row[0].as_str().map(str::to_string))
}

/// File table names are `SHORT~1.EXE|Long Name.exe`; the long name is what runs.
fn long_name(name: &str) -> String {
    name.rsplit('|').next().unwrap_or(name).to_string()
}

/// `x64;1033` → `x64`. `Intel` means x86, and `Arm64` means arm64.
fn arch_from_template(template: &str) -> String {
    match template
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "x64" | "amd64" | "intel64" => "x64",
        "arm64" => "arm64",
        _ => "x86",
    }
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_architectures() {
        assert_eq!(arch_from_template("x64;1033"), "x64");
        assert_eq!(arch_from_template("Intel;1033"), "x86");
        assert_eq!(arch_from_template("Arm64;0"), "arm64");
        assert_eq!(arch_from_template(";1033"), "x86");
    }

    #[test]
    fn file_table_long_names() {
        assert_eq!(long_name("7ZFM~1.EXE|7zFM.exe"), "7zFM.exe");
        assert_eq!(long_name("7z.exe"), "7z.exe");
    }

    fn dirs(rows: &[(&str, &str, &str)]) -> HashMap<String, Vec<String>> {
        rows.iter()
            .map(|(k, p, d)| (k.to_string(), vec![p.to_string(), d.to_string()]))
            .collect()
    }

    #[test]
    fn shortcut_locations() {
        let d = dirs(&[
            ("TARGETDIR", "", "SourceDir"),
            ("ProgramMenuFolder", "TARGETDIR", "."),
            ("ProgMenu7z", "ProgramMenuFolder", "7-ZIP~1|7-Zip"),
            ("Sub", "ProgMenu7z", "Tools:src"),
            ("DesktopFolder", "TARGETDIR", "Desktop"),
            ("INSTALLDIR", "TARGETDIR", "App"),
        ]);
        assert_eq!(location("ProgMenu7z", &d), "Start menu\\7-Zip");
        assert_eq!(location("Sub", &d), "Start menu\\7-Zip\\Tools");
        assert_eq!(location("DesktopFolder", &d), "Desktop");
        assert_eq!(location("INSTALLDIR", &d), "[TARGETDIR]\\App");
        assert_eq!(location("Missing", &d), "[Missing]");
    }

    #[test]
    fn file_references_in_a_target_become_file_names() {
        let name = |k: &str| (k == "f1").then(|| "app.exe".to_string());
        assert_eq!(resolve_file_refs("[#f1]", &name), "app.exe");
        assert_eq!(
            resolve_file_refs("[INSTALLDIR][!f1] x", &name),
            "[INSTALLDIR]app.exe x"
        );
        assert_eq!(resolve_file_refs("[#nope]", &name), "[#nope]");
        assert_eq!(resolve_file_refs("[#broken", &name), "[#broken");
    }

    /// An MSI with one advertised type in the Extension table and two in the Registry
    /// table, one under HKEY_CLASSES_ROOT and one under HKLM\Software\Classes.
    #[test]
    fn file_types_come_from_the_extension_and_registry_tables() {
        use msi::{Column, Insert, PackageType, Value};
        let mut pkg =
            Package::create(PackageType::Installer, std::io::Cursor::new(Vec::new())).unwrap();
        let table = |pkg: &mut Package<_>, name: &str, cols: Vec<Column>, rows: Vec<Vec<Value>>| {
            pkg.create_table(name, cols).unwrap();
            pkg.insert_rows(Insert::into(name).rows(rows)).unwrap();
        };
        let s = |v: &str| Value::from(v);
        table(
            &mut pkg,
            "File",
            vec![
                Column::build("File").primary_key().id_string(72),
                Column::build("FileName").string(255),
            ],
            vec![vec![s("appexe"), s("APP~1.EXE|App.exe")]],
        );
        table(
            &mut pkg,
            "Component",
            vec![
                Column::build("Component").primary_key().id_string(72),
                Column::build("KeyPath").nullable().id_string(72),
            ],
            vec![vec![s("Main"), s("appexe")]],
        );
        table(
            &mut pkg,
            "Extension",
            vec![
                Column::build("Extension").primary_key().string(255),
                Column::build("Component_").primary_key().id_string(72),
                Column::build("ProgId_").nullable().string(255),
            ],
            vec![vec![s("abc"), s("Main"), s("App.abc")]],
        );
        table(
            &mut pkg,
            "Registry",
            vec![
                Column::build("Registry").primary_key().id_string(72),
                Column::build("Root").int16(),
                Column::build("Key").string(255),
                Column::build("Name").nullable().string(255),
                Column::build("Value").nullable().string(0),
            ],
            vec![
                vec![s("r1"), Value::Int(0), s(".xyz"), Value::Null, s("App.xyz")],
                vec![
                    s("r2"),
                    Value::Int(0),
                    s("App.xyz\\shell\\open\\command"),
                    Value::Null,
                    s("\"[#appexe]\" \"%1\""),
                ],
                vec![
                    s("r3"),
                    Value::Int(2),
                    s("Software\\Classes\\.def"),
                    Value::Null,
                    s("App.def"),
                ],
                vec![s("r4"), Value::Int(2), s("Software\\App"), s("x"), s("1")],
            ],
        );
        let mut pkg = Package::open(pkg.into_inner().unwrap()).unwrap();
        let got: Vec<(String, String, String, bool)> = file_types(&mut pkg, &Budget::new(MAX_ROWS))
            .into_iter()
            .map(|f| (f.extension, f.prog_id, f.opens_with, f.advertised))
            .collect();
        // Tables that hold more than an installer's stop the reading, and that is said.
        let small = Budget::new(200);
        file_types(&mut pkg, &small);
        assert!(small.check().unwrap_err().contains("far more"));
        let row = |e: &str, p: &str, o: &str, a: bool| (e.into(), p.into(), o.into(), a);
        assert_eq!(
            got,
            [
                row(".abc", "App.abc", "App.exe", true),
                row(".def", "App.def", "", false),
                row(".xyz", "App.xyz", "App.exe", false),
            ]
        );
    }

    #[test]
    fn a_command_line_names_its_program() {
        assert_eq!(program_of(r#""[INSTALLDIR]7zFM.exe" "%1""#), "7zFM.exe");
        assert_eq!(program_of(r"C:\Tools\app.exe /open %1"), "app.exe");
        assert_eq!(program_of(r#""[#app.exe]" "%1""#), "[#app.exe]");
        assert_eq!(program_of(""), "");
    }

    #[test]
    fn advertised_and_desktop_shortcuts_get_notes() {
        let mut info = InstallerInfo::new(
            crate::InstallerKind::Msi,
            Path::new("a.msi"),
            0,
            String::new(),
        );
        let sc = |name: &str, location: &str, advertised| adtwrap_types::SourceShortcut {
            name: name.into(),
            location: location.into(),
            target: "app.exe".into(),
            advertised,
        };
        info.shortcuts = vec![sc("App", "Desktop", true), sc("Help", "Start menu", false)];
        shortcut_notes(&mut info);
        assert_eq!(info.notes.len(), 2, "{:?}", info.notes);
        assert!(info.notes[0].contains("1 advertised shortcut(s) (App)"));
        assert!(info.notes[0].contains("DISABLEADVTSHORTCUTS=1"));
        assert!(info.notes[1].contains("Remove a public desktop shortcut"));

        info.notes.clear();
        info.shortcuts = vec![sc("Help", "Start menu", false)];
        shortcut_notes(&mut info);
        assert!(info.notes.is_empty());
    }
}
