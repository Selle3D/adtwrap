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
    Ok(())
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
}
