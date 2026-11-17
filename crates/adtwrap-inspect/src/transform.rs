//! MSI transforms (MST): what a transform changes the product to, read from its summary
//! information without applying it.

use std::io::Read;
use std::path::Path;

/// The product a transform applies to and the product it makes of it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct TransformInfo {
    pub from_product_code: String,
    pub from_version: String,
    pub to_product_code: String,
    pub to_version: String,
    pub upgrade_code: Option<String>,
}

impl TransformInfo {
    /// Whether applying the transform gives the product another ProductCode.
    pub fn changes_product_code(&self) -> bool {
        !self
            .from_product_code
            .eq_ignore_ascii_case(&self.to_product_code)
    }
}

/// Reads a transform's summary information. Its Revision Number property holds
/// `{old code}old version;{new code}new version;{upgrade code}`.
pub fn read_transform(path: &Path) -> Result<TransformInfo, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut comp = cfb::CompoundFile::open(file).map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    comp.open_stream("\u{5}SummaryInformation")
        .and_then(|mut s| s.read_to_end(&mut bytes))
        .map_err(|e| format!("no summary information: {e}"))?;
    let revision = string_property(&bytes, 9).ok_or("the summary information has no revision")?;
    parse_revision(&revision).ok_or_else(|| format!("`{revision}` is not a transform's revision"))
}

/// `{A}1.0;{B}1.0;{C}` → codes and versions. The upgrade code is optional.
fn parse_revision(revision: &str) -> Option<TransformInfo> {
    let mut parts = revision.split(';');
    let split = |s: &str| -> Option<(String, String)> {
        let s = s.trim();
        let end = s.find('}')?;
        s.starts_with('{')
            .then(|| (s[..=end].to_uppercase(), s[end + 1..].trim().to_string()))
    };
    let (from_product_code, from_version) = split(parts.next()?)?;
    let (to_product_code, to_version) = split(parts.next()?)?;
    let upgrade_code = parts
        .next()
        .map(|s| s.trim().to_uppercase())
        .filter(|s| s.starts_with('{'));
    Some(TransformInfo {
        from_product_code,
        from_version,
        to_product_code,
        to_version,
        upgrade_code,
    })
}

/// A string (VT_LPSTR) property of the first section of an OLE property set stream.
fn string_property(bytes: &[u8], pid: u32) -> Option<String> {
    let u32_at = |at: usize| -> Option<u32> {
        bytes
            .get(at..at + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    // Header: byte order, version, system, CLSID (28 bytes), then FMTID + offset per section.
    let section = u32_at(44)? as usize;
    let count = u32_at(section + 4)? as usize;
    for n in 0..count.min(1024) {
        let entry = section + 8 + n * 8;
        if u32_at(entry)? != pid {
            continue;
        }
        let at = section + u32_at(entry + 4)? as usize;
        const VT_LPSTR: u32 = 30;
        if u32_at(at)? != VT_LPSTR {
            return None;
        }
        let len = u32_at(at + 4)? as usize;
        let raw = bytes.get(at + 8..at + 8 + len)?;
        let raw = raw.split(|b| *b == 0).next().unwrap_or(raw);
        return Some(String::from_utf8_lossy(raw).into_owned());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn revisions() {
        let t = parse_revision(
            "{23170f69-40c1-2702-2409-000001000000}24.09.00.0;{AAAAAAAA-40C1-2702-2409-000001000000}24.09.00.0;{23170F69-40C1-2702-0000-000004000000}",
        )
        .unwrap();
        assert_eq!(
            t.from_product_code,
            "{23170F69-40C1-2702-2409-000001000000}"
        );
        assert_eq!(t.to_version, "24.09.00.0");
        assert!(t.changes_product_code());
        assert_eq!(
            t.upgrade_code.as_deref(),
            Some("{23170F69-40C1-2702-0000-000004000000}")
        );
        let same = parse_revision("{A}1;{a}1").unwrap();
        assert!(!same.changes_product_code());
        assert_eq!(same.upgrade_code, None);
        assert!(parse_revision("1.0").is_none());
    }

    /// A property set stream with one section holding one string property.
    fn property_set(pid: u32, value: &str) -> Vec<u8> {
        let mut b = vec![0xFE, 0xFF, 0, 0, 0, 0, 0, 0];
        b.extend([0u8; 16]); // CLSID
        b.extend(1u32.to_le_bytes()); // sections
        b.extend([0u8; 16]); // FMTID
        b.extend(48u32.to_le_bytes()); // section offset
        let mut v = value.as_bytes().to_vec();
        v.push(0);
        let mut section = Vec::new();
        section.extend(0u32.to_le_bytes()); // size, unused here
        section.extend(1u32.to_le_bytes());
        section.extend(pid.to_le_bytes());
        section.extend(16u32.to_le_bytes());
        section.extend(30u32.to_le_bytes());
        section.extend((v.len() as u32).to_le_bytes());
        section.extend(v);
        b.extend(section);
        b
    }

    #[test]
    fn string_properties() {
        let b = property_set(9, "{A}1;{B}2");
        assert_eq!(string_property(&b, 9).as_deref(), Some("{A}1;{B}2"));
        assert_eq!(string_property(&b, 7), None);
        assert_eq!(string_property(&b[..40], 9), None);
    }
}
