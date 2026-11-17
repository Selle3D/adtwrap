//! Inspection of real installers. The 7-Zip MSI ships in `testdata`; anything else is
//! read from `ADTWRAP_TEST_INSTALLERS` when set, so the suite runs without them.

use std::path::{Path, PathBuf};

use adtwrap_inspect::{InstallerKind, inspect, suggest};
use adtwrap_types::{Arch, DetectionRule};

fn testdata(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata")
        .join(name)
}

#[test]
fn seven_zip_msi() {
    let info = inspect(&testdata("7z2409-x64.msi")).unwrap();
    assert_eq!(info.kind, InstallerKind::Msi);
    assert_eq!(info.arch.as_deref(), Some("x64"));
    assert_eq!(
        info.product_code.as_deref(),
        Some("{23170F69-40C1-2702-2409-000001000000}")
    );
    assert_eq!(info.manufacturer.as_deref(), Some("Igor Pavlov"));
    assert!(
        info.executables.iter().any(|e| e == "7zFM.exe"),
        "{:?}",
        info.executables
    );
    assert_eq!(info.sha256.len(), 64);
    // Two ordinary Start menu shortcuts, none advertised.
    let names: Vec<_> = info
        .shortcuts
        .iter()
        .map(|s| (s.name.as_str(), s.target.as_str(), s.advertised))
        .collect();
    assert_eq!(
        names,
        [
            ("7-Zip File Manager", "7zFM.exe", false),
            ("7-Zip Help", "7-zip.chm", false)
        ]
    );
    assert!(
        info.shortcuts
            .iter()
            .all(|s| s.location.starts_with("Start menu"))
    );
    // No Icon table: the icon comes from 7zFM.exe in the embedded cabinet.
    assert_eq!(info.icon_source.as_deref(), Some("7zFM.exe in the MSI"));
    let png = info.icon_png.as_deref().unwrap();
    assert!(png.starts_with(b"\x89PNG"));

    let p = suggest(&info);
    let app = &p.project.app;
    assert_eq!(
        (app.vendor.as_str(), app.name.as_str(), app.version.as_str()),
        ("Igor Pavlov", "7-Zip", "24.09")
    );
    assert_eq!(app.arch, Arch::X64);
    assert!(p.missing.is_empty(), "{:?}", p.missing);
    assert_eq!(p.provenance["app.vendor"], "MSI Manufacturer");
    assert_eq!(
        p.project.install[0].params["FilePath"].as_str(),
        Some("7z2409-x64.msi")
    );
    assert_eq!(
        p.project.uninstall[0].params["Action"].as_str(),
        Some("Uninstall")
    );
    assert!(
        matches!(&p.project.detection[0], DetectionRule::Msi { product_code, .. } if product_code.starts_with("{23170F69"))
    );
    let procs: Vec<&str> = p
        .project
        .behaviour
        .processes_to_close
        .iter()
        .map(|p| p.name())
        .collect();
    assert!(procs.contains(&"7zFM"), "{procs:?}");

    // The proposal must pass the same validation a build does.
    let diags = adtwrap_core_like_validate(&p.project);
    assert!(diags.is_empty(), "{diags:?}");
}

fn adtwrap_core_like_validate(project: &adtwrap_types::Project) -> Vec<String> {
    let cat = adtwrap_catalog::get_or_latest("4.1.8");
    adtwrap_types::DeploymentKind::ALL
        .iter()
        .flat_map(|k| {
            project
                .actions(*k)
                .iter()
                .enumerate()
                .map(move |(i, a)| (format!("{}[{i}]", k.key()), a))
        })
        .flat_map(|(at, a)| adtwrap_catalog::validate_action(cat, &at, a))
        .map(|d| d.to_string())
        .collect()
}

#[test]
fn not_an_installer() {
    let dir = std::env::temp_dir().join("adtwrap-inspect-test.txt");
    std::fs::write(&dir, "hello").unwrap();
    assert!(inspect(&dir).is_err());
}

/// `ADTWRAP_TEST_INSTALLERS=C:\path\a.exe;C:\path\b.exe cargo test -p adtwrap-inspect -- --nocapture`
#[test]
fn extra_installers_from_environment() {
    let Ok(list) = std::env::var("ADTWRAP_TEST_INSTALLERS") else {
        return;
    };
    for path in list.split(';').filter(|p| !p.is_empty()) {
        let info = inspect(Path::new(path)).unwrap_or_else(|e| panic!("{path}: {e}"));
        let p = suggest(&info);
        println!(
            "{path}: {:?} {} {} {}",
            info.framework.map(|f| f.name),
            p.project.app.vendor,
            p.project.app.name,
            p.project.app.version
        );
        assert!(!p.project.install.is_empty());
    }
}

/// Transforms made from the 7-Zip MSI with Windows Installer's GenerateTransform: one
/// gives the product a new ProductCode, one only changes ARPHELPLINK.
#[test]
fn seven_zip_transforms() {
    let code = "{23170F69-40C1-2702-2409-000001000000}";
    let t = adtwrap_inspect::read_transform(&testdata("7z-newcode.mst")).unwrap();
    assert_eq!(t.from_product_code, code);
    assert_eq!(t.to_product_code, "{AAAAAAAA-40C1-2702-2409-000001000000}");
    assert_eq!(t.from_version, "24.09.00.0");
    assert!(t.changes_product_code());
    assert!(t.upgrade_code.is_some());

    let t = adtwrap_inspect::read_transform(&testdata("7z-props.mst")).unwrap();
    assert_eq!(t.to_product_code, code);
    assert!(!t.changes_product_code());

    assert!(adtwrap_inspect::read_transform(&testdata("7z2409-x64.msi")).is_err());
}
