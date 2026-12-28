//! From an MSI to a release and on to the next version, through the application layer.
//!
//! The build needs PSAppDeployToolkit 4.1.8 installed as a PowerShell module; without it
//! the test stops after creating the package.

use std::path::Path;

use adtwrap_app::{BuildOptions, Env, NewRequest, build, new_package, new_version, validate};
use adtwrap_workspace::settings::PsadtSource;
use adtwrap_workspace::{Company, Settings};

fn msi() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/7z2409-x64.msi")
}

/// Files and folders under `root`, not counting it.
fn walkdir_count(root: &Path) -> usize {
    let mut n = 0;
    for e in std::fs::read_dir(root).unwrap() {
        let p = e.unwrap().path();
        n += 1;
        if p.is_dir() {
            n += walkdir_count(&p);
        }
    }
    n
}

#[test]
fn msi_to_release_to_next_version() {
    let tmp = tempfile::tempdir().unwrap();
    let mut company = Company::init("Contoso", &tmp.path().join("Contoso")).unwrap();
    company.config.company_name = Some("Contoso Ltd IT".into());
    company.config.branding.accent_color = Some("#0B5CAD".into());
    company.save().unwrap();
    let mut settings = Settings::default();
    settings.paths.psadt_cache = Some(tmp.path().join("cache"));
    settings.features.intune = false;
    settings.features.workspaceone = true;
    let env = Env::fixed("A. Selle", "2026-10-17");

    let made = new_package(
        &company,
        &NewRequest {
            installer: Some(msi()),
            ..Default::default()
        },
        &env,
    )
    .unwrap();
    assert!(
        made.project_dir.ends_with(
            Path::new("Igor Pavlov")
                .join("7-Zip")
                .join("24.09")
                .join("Project")
        )
    );
    assert!(
        made.project_dir
            .join("Files")
            .join("7z2409-x64.msi")
            .is_file()
    );
    assert!(validate(&settings, &made.project_dir).unwrap().is_empty());

    // A colleague has the package open: a build from the command line must not write.
    let colleague = adtwrap_workspace::lock::LockInfo {
        user: "J. Berg".into(),
        machine: "PKG-02".into(),
        since: "now".into(),
        since_epoch: env.epoch,
        token: "their window".into(),
    };
    adtwrap_workspace::lock::take_over(&made.project_dir, &colleague).unwrap();
    let refused = build(
        &settings,
        &company,
        &made.project_dir,
        &BuildOptions::default(),
        &env,
        &mut |_| {},
    );
    assert!(
        matches!(
            refused,
            Err(adtwrap_app::Error::Workspace(
                adtwrap_workspace::Error::Locked { .. }
            ))
        ),
        "{refused:?}"
    );
    assert!(
        !made
            .project_dir
            .parent()
            .unwrap()
            .join("Release")
            .join("PSADT")
            .exists()
    );
    assert_eq!(
        adtwrap_workspace::lock::read(&made.project_dir).unwrap(),
        colleague
    );
    std::fs::remove_file(adtwrap_workspace::lock::path(&made.project_dir)).unwrap();

    if adtwrap_psadt::local_module_versions()
        .iter()
        .all(|v| v != "4.1.8")
    {
        eprintln!("PSAppDeployToolkit 4.1.8 is not installed; the build is skipped");
        return;
    }
    let mut lines = Vec::new();
    let opts = BuildOptions {
        source: Some(PsadtSource::LocalModule),
        ..Default::default()
    };
    let report = build(
        &settings,
        &company,
        &made.project_dir,
        &opts,
        &env,
        &mut |l| lines.push(l.to_string()),
    )
    .unwrap();
    // The 7-Zip MSI is not signed: the report says so (below), the build does not warn.
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    assert_eq!(report.package_name, "Igor_Pavlov_7-Zip_24.09_x64_EN_01");

    let release = report.release;
    let psadt = release.join("PSADT");
    for f in [
        "Invoke-AppDeployToolkit.exe",
        "Invoke-AppDeployToolkit.ps1",
        "PSAppDeployToolkit/PSAppDeployToolkit.psd1",
        "Files/7z2409-x64.msi",
    ] {
        assert!(psadt.join(f).is_file(), "{f}");
    }
    assert!(
        !psadt
            .join("Files")
            .join("Add Setup Files Here.txt")
            .exists(),
        "template placeholders are dropped"
    );
    let script = std::fs::read_to_string(psadt.join("Invoke-AppDeployToolkit.ps1")).unwrap();
    assert!(
        script.contains("AppScriptAuthor = 'A. Selle'")
            && script.contains("Start-ADTMsiProcess -Action 'Install' -FilePath '7z2409-x64.msi'")
    );
    let config = std::fs::read_to_string(psadt.join("Config").join("config.psd1")).unwrap();
    assert!(
        config.contains("CompanyName = 'Contoso Ltd IT'")
            && config.contains("FluentAccentColor = 0xFF0B5CAD"),
        "company defaults reach config.psd1"
    );
    assert!(release.join("Detection").join("Detect-7-Zip.ps1").is_file());
    let manifest: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(release.join("Detection").join("adtwrap-manifest.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(manifest["psadt"]["version"], "4.1.8");
    assert_eq!(manifest["packager"], "A. Selle");
    assert_eq!(
        manifest["commands"]["install"],
        "Invoke-AppDeployToolkit.exe -DeploymentType Install"
    );
    assert!(release.join("SCCM").join("Publish-SCCM.ps1").is_file());
    // No signing set up: the packager hears that Configuration Manager's defaults refuse
    // the unsigned detection script.
    assert!(
        lines
            .iter()
            .any(|l| l == adtwrap_app::UNSIGNED_SCCM_DETECTION),
        "{lines:?}"
    );
    assert!(!release.join("Intune").exists(), "Intune is off");

    // Workspace ONE: the toolkit zipped with the launcher at its root, and the detection
    // script that answers with its exit code.
    let ws1 = release.join("WorkspaceONE");
    let detect = std::fs::read_to_string(ws1.join("Detect-7-Zip-WS1.ps1")).unwrap();
    assert!(detect.contains("exit 1"));
    let zip = zip::ZipArchive::new(
        std::fs::File::open(ws1.join("Igor_Pavlov_7-Zip_24.09_x64_EN_01.zip")).unwrap(),
    )
    .unwrap();
    let names: Vec<String> = zip.file_names().map(|n| n.unwrap().into_owned()).collect();
    for f in [
        "Invoke-AppDeployToolkit.exe",
        "Invoke-AppDeployToolkit.ps1",
        "PSAppDeployToolkit/PSAppDeployToolkit.psd1",
        "Files/7z2409-x64.msi",
    ] {
        assert!(names.iter().any(|n| n == f), "{f}: {names:?}");
    }
    assert_eq!(
        names.len(),
        walkdir_count(&psadt),
        "every file and folder of Release\\PSADT"
    );

    // Publishing takes the release as built: every file matches the manifest's SHA-256.
    let run =
        adtwrap_app::publish::sccm_script_to_run(&settings, &company, &made.project_dir, &env)
            .unwrap();
    assert!(run.content.join("Files").join("7z2409-x64.msi").is_file());
    assert!(run.detection.ends_with("Detect-7-Zip.ps1"));
    drop(run);

    // For Workspace ONE the files to upload are made from the checked release, whatever has
    // become of the zip on the share.
    std::fs::write(ws1.join("Igor_Pavlov_7-Zip_24.09_x64_EN_01.zip"), "planted").unwrap();
    let upload = |company: &Company| {
        let mine = tempfile::tempdir().unwrap();
        adtwrap_app::publish::ws1_upload_to(
            &settings,
            company,
            &made.project_dir,
            &env,
            mine.path(),
        )
        .map(|up| (mine, up))
        .map_err(|e| e.to_string())
    };
    let (_mine, up) = upload(&company).unwrap();
    assert!(up.zip.ends_with("Igor_Pavlov_7-Zip_24.09_x64_EN_01.zip"));
    let mut fresh = zip::ZipArchive::new(std::fs::File::open(&up.zip).unwrap()).unwrap();
    let fresh_names: Vec<String> = fresh
        .file_names()
        .map(|n| n.unwrap().into_owned())
        .collect();
    assert_eq!(fresh_names, names);
    let mut script = String::new();
    std::io::Read::read_to_string(
        &mut fresh.by_name("Invoke-AppDeployToolkit.ps1").unwrap(),
        &mut script,
    )
    .unwrap();
    let built_script = psadt.join("Invoke-AppDeployToolkit.ps1");
    assert_eq!(script, std::fs::read_to_string(&built_script).unwrap());
    assert_eq!(std::fs::read_to_string(&up.detect_script).unwrap(), detect);
    // So are the files for adding the app to Intune by hand, and the same stops them.
    let on_share = release.join("Intune");
    std::fs::create_dir_all(&on_share).unwrap();
    let planted = on_share.join("Igor_Pavlov_7-Zip_24.09_x64_EN_01.intunewin");
    std::fs::write(&planted, "planted").unwrap();
    let mut with_intune = settings.clone();
    with_intune.features.intune = true;
    let for_intune = |settings: &Settings, company: &Company| {
        let mine = tempfile::tempdir().unwrap();
        adtwrap_app::publish::intune_upload_to(
            settings,
            company,
            &made.project_dir,
            &env,
            mine.path(),
        )
        .map(|up| (mine, up))
        .map_err(|e| e.to_string())
    };
    let (_intune, up) = for_intune(&with_intune, &company).unwrap();
    assert_eq!(up.intunewin.file_name(), planted.file_name());
    assert!(std::fs::metadata(&up.intunewin).unwrap().len() > 1000);
    assert!(up.detect_script.ends_with("Detect-7-Zip.ps1"));
    let off = for_intune(&settings, &company).unwrap_err();
    assert!(off.contains("switched off"), "{off}");
    std::fs::remove_dir_all(&on_share).unwrap();
    // Not before a required approval, nor with a changed release or detection script.
    let mut four_eyes = company.clone();
    four_eyes.config.require_approval = Some(true);
    assert!(upload(&four_eyes).is_err());
    let err = for_intune(&with_intune, &four_eyes).unwrap_err();
    assert!(err.contains("approv"), "{err}");
    std::fs::write(&built_script, format!("{script}\ncalc")).unwrap();
    let err = upload(&company).unwrap_err();
    assert!(err.contains("Invoke-AppDeployToolkit.ps1"), "{err}");
    let err = for_intune(&with_intune, &company).unwrap_err();
    assert!(err.contains("Invoke-AppDeployToolkit.ps1"), "{err}");
    std::fs::write(&built_script, &script).unwrap();
    let ws1_script = ws1.join("Detect-7-Zip-WS1.ps1");
    std::fs::write(&ws1_script, format!("{detect}\ncalc")).unwrap();
    let err = upload(&company).unwrap_err();
    assert!(err.contains("is not the detection script"), "{err}");
    std::fs::write(&ws1_script, &detect).unwrap();
    upload(&company).unwrap();

    let docs = made.project_dir.parent().unwrap().join("Documentation");
    let deploy = std::fs::read_to_string(docs.join("README-DEPLOY.md")).unwrap();
    assert!(
        deploy.contains("## Configuration Manager") && !deploy.contains("## Intune"),
        "Intune is off"
    );
    assert!(deploy.contains("## Workspace ONE"));
    assert!(deploy.contains("Upload `Igor_Pavlov_7-Zip_24.09_x64_EN_01.zip`"));
    assert!(deploy.contains("-File Detect-7-Zip-WS1.ps1`"));

    // Turned off, the next build removes the folder.
    settings.features.workspaceone = false;
    build(
        &settings,
        &company,
        &made.project_dir,
        &opts,
        &env,
        &mut |_| {},
    )
    .unwrap();
    assert!(!ws1.exists());
    let report_md = std::fs::read_to_string(docs.join("PACKAGING-REPORT.md")).unwrap();
    assert!(report_md.contains("{23170F69-40C1-2702-2409-000001000000}"));
    // The security review names the installer with its hash, as the build read it.
    let sha = adtwrap_inspect::sha256_file(&made.project_dir.join("Files/7z2409-x64.msi")).unwrap();
    assert!(
        report_md.contains(&format!("| `7z2409-x64.msi` | `{sha}` | not signed |")),
        "{report_md}"
    );
    assert!(report_md.contains("An installer that is not signed carries nothing that vouches"));
    // The manifest's hash of the installer's copy is the one the build read once.
    let manifest =
        std::fs::read_to_string(release.join("Detection").join("adtwrap-manifest.json")).unwrap();
    assert!(manifest.contains(&sha), "{manifest}");

    // A value in each user's HKCU and a file in their AppData: the stub is in Files, the
    // script registers it, and the deploy notes say how it reaches the users.
    let mut project = adtwrap_core::ProjectDir::open(&made.project_dir)
        .unwrap()
        .project;
    project.per_user.registry.push(adtwrap_types::PerUserValue {
        key: r"Software\7-Zip\FM".into(),
        name: "ShowDots".into(),
        kind: adtwrap_types::RegistryType::DWord,
        value: Some(1.into()),
        ..Default::default()
    });
    project.per_user.files.push(adtwrap_types::PerUserFile {
        source: "7zFM.ini".into(),
        destination: "7-Zip".into(),
        ..Default::default()
    });
    adtwrap_app::save_project(&made.project_dir, &project).unwrap();
    let per_user_dir = made.project_dir.join("SupportFiles").join("PerUser");
    std::fs::create_dir_all(&per_user_dir).unwrap();
    std::fs::write(per_user_dir.join("7zFM.ini"), "[FM]\r\n").unwrap();
    assert!(validate(&settings, &made.project_dir).unwrap().is_empty());
    build(
        &settings,
        &company,
        &made.project_dir,
        &opts,
        &env,
        &mut |_| {},
    )
    .unwrap();
    let stub =
        std::fs::read_to_string(psadt.join("Files").join("PerUser-Igor_Pavlov_7-Zip.ps1")).unwrap();
    assert!(stub.starts_with('\u{feff}'));
    assert!(stub.contains(
        r"Set-RegistryValue -Path 'HKCU:\Software\7-Zip\FM' -Name 'ShowDots' -Type 'DWord' -Value 1"
    ));
    assert!(
        psadt
            .join("SupportFiles")
            .join("PerUser")
            .join("7zFM.ini")
            .is_file()
    );
    let script = std::fs::read_to_string(psadt.join("Invoke-AppDeployToolkit.ps1")).unwrap();
    assert!(script.contains("-Key 'Igor_Pavlov_7-Zip' -Description '7-Zip' -Version '24,9,0,1'"));
    assert!(script.contains("Set-ADTActiveSetup -Key 'Igor_Pavlov_7-Zip' -PurgeActiveSetupKey"));
    let deploy = std::fs::read_to_string(docs.join("README-DEPLOY.md")).unwrap();
    assert!(deploy.contains("## Per-user settings"));

    std::fs::write(
        docs.join("NOTES.md"),
        "## Handover to next version\nCheck the file associations.\n",
    )
    .unwrap();
    let (next, _) = new_version(&company, &made.project_dir, "25.01", None).unwrap();
    let notes = std::fs::read_to_string(
        next.parent()
            .unwrap()
            .join("Documentation")
            .join("NOTES.md"),
    )
    .unwrap();
    assert!(notes.contains("Check the file associations."));
    let index = adtwrap_workspace::index::Index::load(&company.root).unwrap();
    assert_eq!(index.entries.len(), 2);

    // The report of the new version lists what differs from 24.09, and only that: the
    // file is compared as adtwrap writes it, whatever its spelling.
    build(&settings, &company, &next, &opts, &env, &mut |_| {}).unwrap();
    let report = std::fs::read_to_string(
        next.parent()
            .unwrap()
            .join("Documentation")
            .join("PACKAGING-REPORT.md"),
    )
    .unwrap();
    let changes = &report[report
        .find("## Changes since 24.09")
        .expect("a changes section")..];
    let changes = &changes[..changes.find("\n## ").unwrap()];
    assert!(
        changes.contains("- version = \"24.09\"\n+ version = \"25.01\""),
        "{changes}"
    );
    // No line is removed and added again as it was: nothing differs only in spelling.
    let removed: Vec<&str> = changes
        .lines()
        .filter_map(|l| l.strip_prefix("- "))
        .collect();
    assert!(
        !changes
            .lines()
            .filter_map(|l| l.strip_prefix("+ "))
            .any(|l| removed.contains(&l)),
        "{changes}"
    );
}
