//! MSIX and APPX packages and bundles: the package manifest inside the archive.
//!
//! A package (`.msix`, `.appx`) has `AppxManifest.xml` at its root; a bundle (`.msixbundle`,
//! `.appxbundle`) has `AppxMetadata\AppxBundleManifest.xml` and a package per architecture
//! or resource inside it, whose manifest gives what the bundle's does not (the display name,
//! the applications).

use std::io::{Read, Seek};
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::InstallerInfo;

/// What an MSIX's identity and properties say.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Manifest {
    pub name: String,
    pub publisher: String,
    pub version: String,
    /// `x64`, `x86`, `arm64`, `neutral`; for a bundle, every architecture it has.
    pub architectures: Vec<String>,
    pub display_name: Option<String>,
    pub publisher_display_name: Option<String>,
    /// `Executable` of each application.
    pub executables: Vec<String>,
    /// The logo the store and Start show, as a path in the package.
    pub logo: Option<String>,
    pub framework: bool,
    pub dependencies: Vec<crate::MsixDependency>,
}

/// The attributes of the first `<tag ...>` in `xml`, with prefixes such as `uap:` ignored
/// on the tag.
fn attributes(xml: &str, tag: &str) -> Option<Vec<(String, String)>> {
    let mut rest = xml;
    loop {
        let start = rest.find('<')?;
        rest = &rest[start + 1..];
        let name_end = rest
            .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
            .unwrap_or(rest.len());
        let name = &rest[..name_end];
        let local = name.rsplit(':').next().unwrap_or(name);
        if local == tag {
            let end = rest.find('>')?;
            return Some(parse_attributes(&rest[name_end..end]));
        }
    }
}

/// Every `<tag ...>` in `xml`. A tag ends at the next `>` or, when it is not closed, at the
/// next `<`: no text is read as part of two tags, so what is kept grows with the manifest's
/// size and not with its square.
fn all_attributes(xml: &str, tag: &str) -> Vec<Vec<(String, String)>> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find('<') {
        rest = &rest[start + 1..];
        let Some(end) = rest.find(['<', '>']) else {
            break;
        };
        let (inside, after) = rest.split_at(end);
        rest = after;
        let name_end = inside
            .find(|c: char| c.is_whitespace() || c == '/')
            .unwrap_or(inside.len());
        if inside[..name_end].rsplit(':').next() == Some(tag) {
            out.push(parse_attributes(&inside[name_end..]));
        }
    }
    out
}

fn parse_attributes(s: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = s;
    while let Some(eq) = rest.find('=') {
        let key = rest[..eq].trim().to_string();
        let after = rest[eq + 1..].trim_start();
        let Some(quote) = after.chars().next().filter(|c| *c == '"' || *c == '\'') else {
            break;
        };
        let Some(close) = after[1..].find(quote) else {
            break;
        };
        out.push((key, unescape(&after[1..1 + close])));
        rest = &after[close + 2..];
    }
    out
}

fn get(attrs: &[(String, String)], key: &str) -> Option<String> {
    attrs.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone())
}

/// The text of the first `<tag>text</tag>`.
fn element_text(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find('<')? + start;
    let t = unescape(xml[start..end].trim());
    (!t.is_empty()).then_some(t)
}

fn unescape(s: &str) -> String {
    s.replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// A package name as Windows allows it: 3 to 50 of `A-Z a-z 0-9 . -`. Anything else is
/// refused, because the name ends up in generated scripts.
fn valid_name(n: &str) -> bool {
    (3..=50).contains(&n.len())
        && n.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
}

/// A display name that is a resource reference names nothing readable.
fn readable(s: Option<String>) -> Option<String> {
    s.filter(|v| !v.starts_with("ms-resource:"))
}

/// Reads a package manifest.
pub fn parse_manifest(xml: &str) -> Option<Manifest> {
    let id = attributes(xml, "Identity")?;
    Some(Manifest {
        name: get(&id, "Name").filter(|n| valid_name(n))?,
        publisher: get(&id, "Publisher").unwrap_or_default(),
        version: get(&id, "Version").unwrap_or_default(),
        architectures: vec![
            get(&id, "ProcessorArchitecture")
                .unwrap_or_else(|| "neutral".into())
                .to_ascii_lowercase(),
        ],
        display_name: readable(element_text(xml, "DisplayName")),
        publisher_display_name: readable(element_text(xml, "PublisherDisplayName")),
        executables: all_attributes(xml, "Application")
            .iter()
            .filter_map(|a| get(a, "Executable"))
            .collect(),
        logo: element_text(xml, "Logo"),
        framework: element_text(xml, "Framework").is_some_and(|t| t.eq_ignore_ascii_case("true")),
        dependencies: dependencies(xml),
    })
}

/// The packages it does not start without. Those it can do without are left out, and so are
/// the frameworks that are part of Windows itself (`Microsoft.UI.Xaml.CBS`).
fn dependencies(xml: &str) -> Vec<crate::MsixDependency> {
    all_attributes(xml, "PackageDependency")
        .iter()
        .filter(|a| {
            !a.iter().any(|(k, v)| {
                k.rsplit(':').next() == Some("Optional") && v.eq_ignore_ascii_case("true")
            })
        })
        .filter_map(|a| {
            Some(crate::MsixDependency {
                name: get(a, "Name")
                    .filter(|n| valid_name(n) && !n.to_ascii_lowercase().ends_with(".cbs"))?,
                publisher: get(a, "Publisher").unwrap_or_default(),
                min_version: get(a, "MinVersion").unwrap_or_default(),
            })
        })
        .collect()
}

/// The package family name: the name and a hash of the publisher, as Windows makes it.
pub fn family_name(name: &str, publisher: &str) -> String {
    const ALPHABET: &[u8] = b"0123456789abcdefghjkmnpqrstvwxyz";
    let utf16: Vec<u8> = publisher
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let hash = Sha256::digest(&utf16);
    // The first eight bytes, one zero bit after them: thirteen groups of five bits.
    let bits = u128::from_be_bytes([
        hash[0], hash[1], hash[2], hash[3], hash[4], hash[5], hash[6], hash[7], 0, 0, 0, 0, 0, 0,
        0, 0,
    ]);
    let id: String = (0..13)
        .map(|i| ALPHABET[((bits >> (123 - 5 * i)) & 0x1f) as usize] as char)
        .collect();
    format!("{name}_{id}")
}

fn read_entry<R: Read + Seek>(zip: &mut zip::ZipArchive<R>, name: &str) -> Option<Vec<u8>> {
    let f = zip.by_name(name).ok()?;
    let lower = name.to_ascii_lowercase();
    let max = if lower.ends_with(".xml") {
        crate::MAX_TEXT
    } else if lower.ends_with(".appx") || lower.ends_with(".msix") {
        crate::MAX_BLOB
    } else {
        crate::MAX_ICON
    };
    // The size in the header is the packer's claim; the read is capped either way.
    if f.size() > max {
        return None;
    }
    crate::read_limited(f, max).ok()
}

fn text(bytes: Vec<u8>) -> String {
    String::from_utf8_lossy(&bytes)
        .trim_start_matches('\u{feff}')
        .to_string()
}

/// The logo at `logo` or its scaled variants (`Logo.scale-200.png`), largest first.
fn logo_png<R: Read + Seek>(zip: &mut zip::ZipArchive<R>, logo: &str) -> Option<Vec<u8>> {
    let logo = logo.replace('\\', "/");
    if let Some(b) = read_entry(zip, &logo) {
        return Some(b);
    }
    let (stem, ext) = logo.rsplit_once('.')?;
    let mut variants: Vec<String> = zip
        .file_names()
        .filter_map(|n| n.ok().map(|n| n.into_owned()))
        .filter(|n| {
            n.split_at_checked(stem.len())
                .is_some_and(|(start, rest)| !rest.is_empty() && start.eq_ignore_ascii_case(stem))
                && n.to_ascii_lowercase()
                    .ends_with(&format!(".{}", ext.to_ascii_lowercase()))
        })
        .collect();
    variants.sort_by_key(|n| std::cmp::Reverse(scale(n)));
    variants.into_iter().find_map(|n| read_entry(zip, &n))
}

fn scale(name: &str) -> u32 {
    // `scale-200`: the number is the part after the word.
    let mut parts = name.split(['.', '_', '-']);
    parts
        .find(|p| p.eq_ignore_ascii_case("scale") || p.eq_ignore_ascii_case("targetsize"))
        .and_then(|_| parts.next())
        .and_then(|n| n.parse().ok())
        .unwrap_or(0)
}

/// Reads a package or bundle at `path` into `info`.
pub fn read(path: &Path, info: &mut InstallerInfo) -> Result<(), String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
    let (manifest, icon) = if let Some(m) = read_entry(&mut zip, "AppxManifest.xml") {
        let m = parse_manifest(&text(m)).ok_or("the package manifest has no Identity")?;
        let icon = m.logo.as_deref().and_then(|l| logo_png(&mut zip, l));
        (m, icon)
    } else if let Some(b) = read_entry(&mut zip, "AppxMetadata/AppxBundleManifest.xml") {
        bundle(&mut zip, &text(b))?
    } else {
        return Err("no AppxManifest.xml or AppxBundleManifest.xml in the archive".into());
    };

    info.product_name = Some(
        manifest
            .display_name
            .clone()
            .unwrap_or_else(|| manifest.name.clone()),
    );
    info.product_version = Some(manifest.version.clone());
    info.manufacturer = manifest
        .publisher_display_name
        .clone()
        .or_else(|| publisher_cn(&manifest.publisher));
    let archs = &manifest.architectures;
    info.arch = ["x64", "arm64", "x86"]
        .into_iter()
        .find(|a| archs.iter().any(|x| x == a))
        .map(str::to_string)
        .or_else(|| Some("x64".into()));
    info.executables = manifest
        .executables
        .iter()
        .map(|e| e.rsplit(['\\', '/']).next().unwrap_or(e).to_string())
        .collect();
    if let Some(png) = icon {
        info.icon_png = Some(png);
        info.icon_source = Some("the package logo".into());
    }
    info.msix = Some(crate::MsixIdentity {
        name: manifest.name.clone(),
        publisher: manifest.publisher.clone(),
        family_name: family_name(&manifest.name, &manifest.publisher),
        version: manifest.version.clone(),
        architectures: manifest.architectures.clone(),
        framework: manifest.framework,
        dependencies: manifest.dependencies.clone(),
    });
    if !manifest.framework && !manifest.dependencies.is_empty() {
        let needs: Vec<_> = manifest
            .dependencies
            .iter()
            .map(|d| d.name.as_str())
            .collect();
        info.notes.push(format!(
            "The MSIX needs {}: add the .appx or .msix of each as a prerequisite. Windows installs the MSIX without them and reports no error, but the app does not start where one is missing.",
            needs.join(", ")
        ));
    }
    info.notes.push(
        "An MSIX installs only where its signer is trusted: a certificate the device does not trust already has to be deployed first.".into(),
    );
    info.notes.push(
        "Intune can also deploy an MSIX as a line-of-business app, without the toolkit.".into(),
    );
    Ok(())
}

/// `CN=Contoso, O=Contoso Ltd` gives `Contoso`.
fn publisher_cn(publisher: &str) -> Option<String> {
    publisher
        .split(',')
        .find_map(|p| p.trim().strip_prefix("CN="))
        .map(|s| s.trim_matches('"').to_string())
}

/// A bundle's identity, with the display name, applications and logo of its first
/// application package.
fn bundle<R: Read + Seek>(
    zip: &mut zip::ZipArchive<R>,
    xml: &str,
) -> Result<(Manifest, Option<Vec<u8>>), String> {
    let id = attributes(xml, "Identity").ok_or("the bundle manifest has no Identity")?;
    let packages = all_attributes(xml, "Package");
    let apps: Vec<&Vec<(String, String)>> = packages
        .iter()
        .filter(|p| get(p, "Type").is_none_or(|t| t.eq_ignore_ascii_case("application")))
        .collect();
    let mut m = Manifest {
        name: get(&id, "Name")
            .filter(|n| valid_name(n))
            .ok_or("the bundle has no valid name")?,
        publisher: get(&id, "Publisher").unwrap_or_default(),
        version: get(&id, "Version").unwrap_or_default(),
        architectures: apps
            .iter()
            .filter_map(|p| get(p, "Architecture"))
            .map(|a| a.to_ascii_lowercase())
            .collect(),
        ..Default::default()
    };
    let mut icon = None;
    if let Some(inner) = apps
        .iter()
        .filter_map(|p| get(p, "FileName"))
        .find_map(|f| read_entry(zip, &f))
        && let Ok(mut inner) = zip::ZipArchive::new(std::io::Cursor::new(inner))
        && let Some(x) = read_entry(&mut inner, "AppxManifest.xml")
        && let Some(p) = parse_manifest(&text(x))
    {
        // The bundle's own version can differ (Windows Terminal's 3001.x holds 1.x
        // packages); what is provisioned and listed is the package's.
        if !p.version.is_empty() {
            m.version = p.version;
        }
        m.display_name = p.display_name;
        m.publisher_display_name = p.publisher_display_name;
        m.executables = p.executables;
        m.dependencies = p.dependencies;
        icon = p.logo.as_deref().and_then(|l| logo_png(&mut inner, l));
    }
    Ok((m, icon))
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<Package xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10" xmlns:uap="http://schemas.microsoft.com/appx/manifest/uap/windows10">
  <Identity Name="Contoso.Notes" Publisher="CN=Contoso, O=Contoso Ltd, C=SE" Version="2.4.1.0" ProcessorArchitecture="x64" />
  <Properties>
    <DisplayName>Contoso Notes &amp; More</DisplayName>
    <PublisherDisplayName>Contoso</PublisherDisplayName>
    <Logo>Assets\StoreLogo.png</Logo>
  </Properties>
  <Applications>
    <Application Id="App" Executable="bin\Notes.exe" EntryPoint="Windows.FullTrustApplication" />
  </Applications>
</Package>"#;

    #[test]
    fn a_logo_gives_its_scale() {
        assert_eq!(scale("Assets/StoreLogo.scale-200.png"), 200);
        assert_eq!(scale("Assets/Logo.targetsize-48_altform-unplated.png"), 48);
        assert_eq!(scale("Assets/Logo.contrast-black_scale-100.png"), 100);
        assert_eq!(scale("Assets/StoreLogo.png"), 0);
    }

    /// The largest variant is taken, and a name in other letters is passed over.
    #[test]
    fn the_largest_logo_is_taken() {
        use std::io::Write as _;
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let plain = zip::write::SimpleFileOptions::default();
        for (name, text) in [
            ("Logo.scale-100.png", "small"),
            ("Logo.scale-400.png", "large"),
            ("Logå.scale-800.png", "other"),
        ] {
            zip.start_file(name, plain).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
        let mut zip = zip::ZipArchive::new(zip.finish().unwrap()).unwrap();
        assert_eq!(logo_png(&mut zip, "Logo.png").unwrap(), b"large");
    }

    #[test]
    fn a_manifest_gives_its_identity() {
        let m = parse_manifest(MANIFEST).unwrap();
        assert_eq!(m.name, "Contoso.Notes");
        assert_eq!(m.publisher, "CN=Contoso, O=Contoso Ltd, C=SE");
        assert_eq!(m.version, "2.4.1.0");
        assert_eq!(m.architectures, ["x64"]);
        assert_eq!(m.display_name.as_deref(), Some("Contoso Notes & More"));
        assert_eq!(m.executables, ["bin\\Notes.exe"]);
        assert_eq!(m.logo.as_deref(), Some("Assets\\StoreLogo.png"));
    }

    /// Otherwise a small manifest of unclosed tags takes all the memory there is.
    #[test]
    fn an_unclosed_tag_does_not_take_the_next_ones_attributes() {
        let xml = format!("{}>", "<Application a=\"\"".repeat(100));
        let tags = all_attributes(&xml, "Application");
        assert_eq!(tags.len(), 100);
        assert!(tags.iter().all(|t| t.len() == 1));
    }

    /// Checked against package family names Windows gives.
    #[test]
    fn the_family_name_is_windows_own() {
        assert_eq!(
            family_name(
                "Microsoft.WindowsCalculator",
                "CN=Microsoft Corporation, O=Microsoft Corporation, L=Redmond, S=Washington, C=US"
            ),
            "Microsoft.WindowsCalculator_8wekyb3d8bbwe"
        );
    }

    fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut buf);
            for (name, data) in files {
                z.start_file(*name, zip::write::SimpleFileOptions::default())
                    .unwrap();
                std::io::Write::write_all(&mut z, data).unwrap();
            }
            z.finish().unwrap();
        }
        buf.into_inner()
    }

    #[test]
    fn a_package_and_a_bundle_are_read() {
        let dir = tempfile::tempdir().unwrap();
        let png = b"\x89PNG fake";
        let package = zip_of(&[
            ("AppxManifest.xml", MANIFEST.as_bytes()),
            ("Assets/StoreLogo.scale-200.png", png),
        ]);
        let path = dir.path().join("notes.msix");
        std::fs::write(&path, &package).unwrap();
        let mut info = crate::InstallerInfo::new(crate::InstallerKind::Msix, &path, 1, "x".into());
        read(&path, &mut info).unwrap();
        assert_eq!(info.product_name.as_deref(), Some("Contoso Notes & More"));
        assert_eq!(info.manufacturer.as_deref(), Some("Contoso"));
        assert_eq!(info.product_version.as_deref(), Some("2.4.1.0"));
        assert_eq!(info.arch.as_deref(), Some("x64"));
        assert_eq!(info.executables, ["Notes.exe"]);
        assert_eq!(info.icon_png.as_deref(), Some(&png[..]));
        let id = info.msix.unwrap();
        assert!(id.family_name.starts_with("Contoso.Notes_"));

        let bundle_manifest = r#"<Bundle><Identity Name="Contoso.Notes" Publisher="CN=Contoso" Version="2.4.1.0" />
<Packages><Package Type="application" Architecture="x86" FileName="notes_x86.msix" /><Package Type="application" Architecture="x64" FileName="notes_x64.msix" /><Package Type="resource" FileName="notes_sv.msix" /></Packages></Bundle>"#;
        let bundle = zip_of(&[
            (
                "AppxMetadata/AppxBundleManifest.xml",
                bundle_manifest.as_bytes(),
            ),
            ("notes_x86.msix", &package),
            ("notes_x64.msix", &package),
        ]);
        let path = dir.path().join("notes.msixbundle");
        std::fs::write(&path, &bundle).unwrap();
        let mut info = crate::InstallerInfo::new(crate::InstallerKind::Msix, &path, 1, "x".into());
        read(&path, &mut info).unwrap();
        assert_eq!(info.product_name.as_deref(), Some("Contoso Notes & More"));
        assert_eq!(info.arch.as_deref(), Some("x64"));
        assert_eq!(info.msix.unwrap().architectures, ["x86", "x64"]);
    }

    #[test]
    fn a_manifest_gives_the_packages_it_needs() {
        let xml = MANIFEST.replace(
            "<Applications>",
            r#"<Dependencies>
    <TargetDeviceFamily Name="Windows.Desktop" MinVersion="10.0.19041.0" />
    <PackageDependency Name="Microsoft.UI.Xaml.2.8" MinVersion="8.2305.5001.0" Publisher="CN=Microsoft" />
    <PackageDependency Name="Contoso.Extra" MinVersion="1.0.0.0" Publisher="CN=Contoso" uap6:Optional="true" />
    <PackageDependency Name="Microsoft.UI.Xaml.CBS" MinVersion="1.0.0.0" Publisher="CN=Microsoft" />
  </Dependencies>
  <Applications>"#,
        );
        let m = parse_manifest(&xml).unwrap();
        assert!(!m.framework);
        assert_eq!(m.dependencies.len(), 1, "{:?}", m.dependencies);
        assert_eq!(m.dependencies[0].name, "Microsoft.UI.Xaml.2.8");
        assert_eq!(m.dependencies[0].min_version, "8.2305.5001.0");
        assert!(parse_manifest(MANIFEST).unwrap().dependencies.is_empty());
        let xml = MANIFEST.replace("<Properties>", "<Properties><Framework>true</Framework>");
        assert!(parse_manifest(&xml).unwrap().framework);
    }

    #[test]
    fn a_stream_past_its_limit_is_refused() {
        assert_eq!(crate::read_limited(&[7u8; 10][..], 10).unwrap().len(), 10);
        assert!(crate::read_limited(&[7u8; 11][..], 10).is_err());
    }

    #[test]
    fn a_name_windows_would_refuse_is_refused() {
        for name in [
            "A\nWrite-Output PWNED",
            "x\u{2019};calc;\u{2019}",
            "ab",
            "a b c",
        ] {
            let xml = MANIFEST.replace("Contoso.Notes", name);
            assert!(parse_manifest(&xml).is_none(), "{name:?}");
        }
        assert!(parse_manifest(MANIFEST).is_some());
    }
}
