//! EXE installers: PE architecture, version information, icon resources and the
//! installer framework.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use object::LittleEndian as LE;
use object::pe;
use object::read::pe::{ImageNtHeaders, PeFile, ResourceDirectory, ResourceDirectoryEntryData};

use crate::{InstallerInfo, framework, icon};

/// How much of the start of the file to read. Installer stubs, their resources and the
/// framework markers all sit at the front; the payload behind them can be gigabytes.
const HEAD: u64 = 32 << 20;
const TAIL: u64 = 2 << 20;

const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;
const RT_VERSION: u16 = 16;

pub fn read(path: &Path, size: u64, info: &mut InstallerInfo) -> std::io::Result<()> {
    let mut file = std::fs::File::open(path)?;
    let mut head = Vec::with_capacity(HEAD.min(size) as usize);
    (&mut file).take(HEAD).read_to_end(&mut head)?;
    let mut tail = Vec::new();
    if size > HEAD {
        file.seek(SeekFrom::Start(size.saturating_sub(TAIL).max(HEAD)))?;
        file.read_to_end(&mut tail)?;
    }

    let pe = parse_pe(&head);
    if let Some(pe) = &pe {
        info.arch = Some(pe.arch.to_string());
        let v = &pe.version;
        info.product_name = v
            .get("ProductName")
            .or_else(|| v.get("FileDescription"))
            .cloned();
        // Without a ProductVersion, a version in the product's name ("Meshmixer 3.5") says
        // more than the setup stub's own FileVersion.
        let in_name = v
            .get("ProductName")
            .and_then(|n| n.split_whitespace().last())
            .map(|w| w.trim_start_matches(['v', 'V']))
            .filter(|w| {
                w.contains('.')
                    && w.split('.')
                        .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
            })
            .map(str::to_string);
        info.product_version = v
            .get("ProductVersion")
            .filter(|s| !s.trim().is_empty())
            .or(in_name.as_ref())
            .or_else(|| v.get("FileVersion"))
            .map(|s| clean_version(s));
        info.manufacturer = v.get("CompanyName").cloned();
        if let Some(png) = &pe.icon_png {
            info.icon_png = Some(png.clone());
            info.icon_source = Some("EXE icon resource".into());
        }
    }

    let version_text: Vec<u8> = pe
        .as_ref()
        .map(|p| {
            p.version
                .values()
                .flat_map(|s| s.bytes().chain(*b"\n"))
                .collect()
        })
        .unwrap_or_default();
    let sections: Vec<u8> = pe
        .as_ref()
        .map(|p| p.section_names.join("\n").into_bytes())
        .unwrap_or_default();
    info.framework = framework::detect(&[&sections, &version_text, &head, &tail]);

    match info.framework {
        None => info.notes.push(
            "The installer framework was not recognised; find the silent switches in the vendor's documentation.".into(),
        ),
        Some(f) => {
            if let Some(note) = f.note {
                info.notes.push(note.into());
            }
        }
    }
    if info.arch.as_deref() == Some("x86") {
        info.notes.push(
            "The architecture comes from the installer stub, which is often 32-bit even for a 64-bit application.".into(),
        );
    }
    Ok(())
}

struct PeInfo {
    arch: &'static str,
    version: HashMap<String, String>,
    section_names: Vec<String>,
    icon_png: Option<Vec<u8>>,
}

fn parse_pe(data: &[u8]) -> Option<PeInfo> {
    match object::FileKind::parse(data).ok()? {
        object::FileKind::Pe32 => parse_pe_as::<pe::ImageNtHeaders32>(data),
        object::FileKind::Pe64 => parse_pe_as::<pe::ImageNtHeaders64>(data),
        _ => None,
    }
}

fn parse_pe_as<Pe: ImageNtHeaders>(data: &[u8]) -> Option<PeInfo> {
    let file = PeFile::<Pe>::parse(data).ok()?;
    let arch = match file.nt_headers().file_header().machine.get(LE) {
        pe::IMAGE_FILE_MACHINE_AMD64 => "x64",
        pe::IMAGE_FILE_MACHINE_ARM64 => "arm64",
        _ => "x86",
    };
    let sections = file.section_table();
    let section_names = sections
        .iter()
        .map(|s| {
            String::from_utf8_lossy(&s.name)
                .trim_end_matches('\0')
                .to_string()
        })
        .collect();
    let resources = file
        .data_directories()
        .resource_directory(data, &sections)
        .ok()
        .flatten();
    let lookup = |rva: u32, len: u32| {
        sections
            .pe_data_at(data, rva)
            .and_then(|d| d.get(..len as usize))
    };

    let mut version = HashMap::new();
    let mut icon_png = None;
    if let Some(dir) = resources {
        if let Some(bytes) =
            first_resource(dir, RT_VERSION, None).and_then(|(rva, len)| lookup(rva, len))
        {
            version = parse_version_info(bytes);
        }
        icon_png = largest_icon(dir, &lookup);
    }
    Some(PeInfo {
        arch,
        version,
        section_names,
        icon_png,
    })
}

/// The data (RVA, size) of the first resource of `kind`, optionally with a given id.
fn first_resource(dir: ResourceDirectory<'_>, kind: u16, id: Option<u16>) -> Option<(u32, u32)> {
    let root = dir.root().ok()?;
    let type_entry = root
        .entries
        .iter()
        .find(|e| e.name_or_id().id() == Some(kind))?;
    let names = type_entry.data(dir).ok()?.table()?;
    let name_entry = names
        .entries
        .iter()
        .find(|e| id.is_none() || e.name_or_id().id() == id)?;
    let langs = name_entry.data(dir).ok()?.table()?;
    let lang = langs.entries.first()?;
    match lang.data(dir).ok()? {
        ResourceDirectoryEntryData::Data(d) => Some((d.offset_to_data.get(LE), d.size.get(LE))),
        ResourceDirectoryEntryData::Table(_) => None,
    }
}

/// The largest image of the first icon group, as PNG.
fn largest_icon<'a>(
    dir: ResourceDirectory<'_>,
    lookup: &impl Fn(u32, u32) -> Option<&'a [u8]>,
) -> Option<Vec<u8>> {
    let (rva, len) = first_resource(dir, RT_GROUP_ICON, None)?;
    let group = lookup(rva, len)?;
    let count = u16::from_le_bytes(group.get(4..6)?.try_into().ok()?) as usize;
    let best = (0..count)
        .filter_map(|i| group.get(6 + i * 14..6 + (i + 1) * 14))
        .max_by_key(|e| {
            let w = if e[0] == 0 { 256 } else { e[0] as u32 };
            let bits = u16::from_le_bytes([e[6], e[7]]);
            (w, bits)
        })?;
    let bit_count = u16::from_le_bytes([best[6], best[7]]);
    let id = u16::from_le_bytes([best[12], best[13]]);
    let (rva, len) = first_resource(dir, RT_ICON, Some(id))?;
    icon::from_icon_resource(best[0], best[1], bit_count, lookup(rva, len)?)
}

/// The icon of a whole PE file held in memory (an MSI Icon table entry can be one).
pub fn icon_png(bytes: &[u8]) -> Option<Vec<u8>> {
    parse_pe(bytes).and_then(|p| p.icon_png)
}

/// The string table of a `VS_VERSIONINFO` resource: `CompanyName`, `ProductName`, ...
fn parse_version_info(data: &[u8]) -> HashMap<String, String> {
    let mut out = HashMap::new();
    walk_block(data, 0, data.len(), false, &mut out);
    out
}

/// Each block is `wLength, wValueLength, wType, szKey, padding, value, padding, children`.
/// Inside a string table (`strings`) every value is text: `wType` 1 counts its length in
/// characters, 0 in bytes, as WiX writes it (Burn bundles such as the Visual C++
/// redistributable).
fn walk_block(
    data: &[u8],
    start: usize,
    end: usize,
    strings: bool,
    out: &mut HashMap<String, String>,
) {
    let mut pos = start;
    while pos + 6 <= end {
        let len = u16::from_le_bytes([data[pos], data[pos + 1]]) as usize;
        if len < 6 || pos + len > end {
            return;
        }
        let value_len = u16::from_le_bytes([data[pos + 2], data[pos + 3]]) as usize;
        let is_text = u16::from_le_bytes([data[pos + 4], data[pos + 5]]) == 1;
        let (key, after_key) = read_utf16z(data, pos + 6, pos + len);
        let value_start = align4(after_key);
        let block_end = pos + len;
        let value_bytes = if is_text { value_len * 2 } else { value_len };
        if strings {
            if value_len > 0 {
                let (value, _) =
                    read_utf16z(data, value_start, block_end.min(value_start + value_bytes));
                if !value.trim().is_empty() {
                    out.insert(key, value.trim().to_string());
                }
            }
        } else {
            // VS_VERSION_INFO carries a binary VS_FIXEDFILEINFO; the children follow it.
            let children = align4(value_start + value_bytes);
            match key.as_str() {
                "VS_VERSION_INFO" | "StringFileInfo" => {
                    walk_block(data, children, block_end, false, out)
                }
                // A string table, named by its language and code page: `040904b0`.
                k if k.len() == 8 => walk_block(data, children, block_end, true, out),
                _ => {}
            }
        }
        pos = align4(block_end);
    }
}

fn read_utf16z(data: &[u8], start: usize, end: usize) -> (String, usize) {
    let mut units = Vec::new();
    let mut pos = start;
    while pos + 1 < end {
        let u = u16::from_le_bytes([data[pos], data[pos + 1]]);
        pos += 2;
        if u == 0 {
            break;
        }
        units.push(u);
    }
    (String::from_utf16_lossy(&units), pos)
}

fn align4(n: usize) -> usize {
    (n + 3) & !3
}

/// `24, 9, 0, 0` and `24.09.0.0 ` → `24.09.0.0`.
fn clean_version(s: &str) -> String {
    s.trim().replace(", ", ".").replace(',', ".")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utf16z(s: &str) -> Vec<u8> {
        s.encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect()
    }

    fn block(key: &str, text_value: Option<&str>, children: &[Vec<u8>]) -> Vec<u8> {
        let mut body = utf16z(key);
        let header = 6;
        while !(header + body.len()).is_multiple_of(4) {
            body.push(0);
        }
        let mut value_len = 0u16;
        if let Some(v) = text_value {
            let v = utf16z(v);
            value_len = (v.len() / 2) as u16;
            body.extend(v);
        }
        for c in children {
            while !(header + body.len()).is_multiple_of(4) {
                body.push(0);
            }
            body.extend(c);
        }
        let mut out = Vec::new();
        out.extend(((header + body.len()) as u16).to_le_bytes());
        out.extend(value_len.to_le_bytes());
        out.extend(u16::from(text_value.is_some()).to_le_bytes());
        out.extend(body);
        out
    }

    #[test]
    fn version_info_strings() {
        let strings = block(
            "040904b0",
            None,
            &[
                block("CompanyName", Some("VideoLAN"), &[]),
                block("ProductVersion", Some("3, 0, 21, 0"), &[]),
            ],
        );
        let sfi = block("StringFileInfo", None, &[strings]);
        let root = block("VS_VERSION_INFO", None, &[sfi]);
        let v = parse_version_info(&root);
        assert_eq!(v["CompanyName"], "VideoLAN");
        assert_eq!(clean_version(&v["ProductVersion"]), "3.0.21.0");
    }

    /// WiX writes the strings as binary values, their length in bytes.
    #[test]
    fn version_info_strings_counted_in_bytes() {
        let binary = |key: &str, value: &str| {
            let mut b = block(key, Some(value), &[]);
            let chars = u16::from_le_bytes([b[2], b[3]]);
            b[2..4].copy_from_slice(&(chars * 2).to_le_bytes());
            b[4..6].copy_from_slice(&0u16.to_le_bytes());
            b
        };
        let strings = block(
            "040904E4",
            None,
            &[
                binary("CompanyName", "Microsoft Corporation"),
                block("InternalName", Some("setup"), &[]),
                binary("ProductVersion", "14.44.35211.0"),
            ],
        );
        let root = block(
            "VS_VERSION_INFO",
            None,
            &[block("StringFileInfo", None, &[strings])],
        );
        let v = parse_version_info(&root);
        assert_eq!(v["CompanyName"], "Microsoft Corporation");
        assert_eq!(v["InternalName"], "setup");
        assert_eq!(v["ProductVersion"], "14.44.35211.0");
    }
}
