//! MSI: summary information, the Property table, the File table and the Icon table.

use std::collections::HashMap;
use std::io::Read;
use std::path::Path;

use msi::{Package, Select};

use crate::{InstallerInfo, framework, icon};

pub fn read(path: &Path, info: &mut InstallerInfo) -> Result<(), String> {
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

    let props = properties(&mut pkg)?;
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
        let mut exes: Vec<String> = rows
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
    info.shortcuts = shortcuts(&mut pkg, get("DISABLEADVTSHORTCUTS").is_some());
    shortcut_notes(info);

    // The ARP icon names a row in the Icon table; its binary lives in stream `Icon.<name>`.
    let icon_name = get("ARPPRODUCTICON").or_else(|| first_icon(&mut pkg));
    if let Some(name) = icon_name {
        let stream = format!("Icon.{name}");
        if let Ok(mut reader) = pkg.read_stream(&stream) {
            let mut bytes = Vec::new();
            if reader.read_to_end(&mut bytes).is_ok()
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
    }

    // No Icon table entry (7-Zip, for one): take the icon of the program the MSI installs,
    // read out of its embedded cabinet.
    if info.icon_png.is_none()
        && let Some((name, png)) = program_icon(&mut pkg, info.product_name.as_deref())
    {
        info.icon_png = Some(png);
        info.icon_source = Some(format!("{name} in the MSI"));
    }
    Ok(())
}

/// The installed program most likely to be "the app": one with a shortcut, then one whose
/// name looks like the product, then the largest. Its icon is read from the copy inside the
/// MSI's embedded cabinet.
fn program_icon<F: std::io::Read + std::io::Seek>(
    pkg: &mut Package<F>,
    product: Option<&str>,
) -> Option<(String, Vec<u8>)> {
    if !pkg.has_table("File") {
        return None;
    }
    // (file key, long name, component, size)
    let files: Vec<(String, String, String, i64)> = pkg
        .select_rows(Select::table("File").columns(&["File", "FileName", "Component_", "FileSize"]))
        .ok()?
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
                rows.filter_map(|r| r[0].as_str().map(str::to_string))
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
    let cabinets: Vec<String> = pkg
        .select_rows(Select::table("Media").columns(&["Cabinet"]))
        .ok()?
        .filter_map(|r| {
            r[0].as_str()
                .and_then(|c| c.strip_prefix('#'))
                .map(str::to_string)
        })
        .collect();
    for cab_name in cabinets {
        let mut bytes = Vec::new();
        if pkg
            .read_stream(&cab_name)
            .ok()?
            .read_to_end(&mut bytes)
            .is_err()
        {
            continue;
        }
        let Ok(mut cab) = cab::Cabinet::new(std::io::Cursor::new(bytes)) else {
            continue;
        };
        for (key, name, _, _) in &ranked {
            let Ok(mut reader) = cab.read_file(key) else {
                continue;
            };
            let mut exe = Vec::new();
            if reader.read_to_end(&mut exe).is_ok()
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
    let rows: Vec<[String; 4]> = rows
        .map(|r| std::array::from_fn(|i| r[i].as_str().unwrap_or_default().to_string()))
        .collect();
    let dirs = table_map(
        pkg,
        "Directory",
        &["Directory", "Directory_Parent", "DefaultDir"],
    );
    let files = table_map(pkg, "File", &["File", "FileName"]);
    let components = table_map(pkg, "Component", &["Component", "KeyPath"]);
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

/// A table's rows keyed by their first column, the other columns as values.
fn table_map<F: std::io::Read + std::io::Seek>(
    pkg: &mut Package<F>,
    table: &str,
    columns: &[&str],
) -> HashMap<String, Vec<String>> {
    if !pkg.has_table(table) {
        return HashMap::new();
    }
    pkg.select_rows(Select::table(table).columns(columns))
        .map(|rows| {
            rows.filter_map(|r| {
                let key = r[0].as_str()?.to_string();
                let rest = (1..columns.len())
                    .map(|i| r[i].as_str().unwrap_or_default().to_string())
                    .collect();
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
) -> Result<HashMap<String, String>, String> {
    let rows = pkg
        .select_rows(Select::table("Property").columns(&["Property", "Value"]))
        .map_err(|e| e.to_string())?;
    Ok(rows
        .filter_map(|row| {
            Some((
                row[0].as_str()?.to_string(),
                row[1].as_str().unwrap_or_default().to_string(),
            ))
        })
        .collect())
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
