//! Renders a full project into the real PSADT 4.1.8 template and compares it with
//! `tests/golden/7zip.ps1`. After an intentional change, review the diff and re-bless:
//!
//! ```powershell
//! $env:ADTWRAP_BLESS = 1; cargo test -p adtwrap-gen --test golden; Remove-Item Env:ADTWRAP_BLESS
//! ```

use std::path::Path;

use adtwrap_gen::{ScriptOptions, script};
use adtwrap_types::*;

fn project() -> Project {
    let mut p = Project::new(App::new("Igor Pavlov", "7-Zip", "24.09"));
    p.app.author = Some("A. Selle".into());
    p.deployment.oobe_detection = false;
    p.deployment.deploy_mode = DeployMode::Silent;
    p.behaviour.processes_to_close = vec![
        ProcessToClose::Name("7zFM".into()),
        ProcessToClose::Described {
            name: "7zG".into(),
            description: "7-Zip".into(),
        },
    ];
    p.behaviour.custom_message = Some("Save your archives first.".into());
    p.behaviour.restart_prompt = true;
    p.behaviour.restart_countdown = Some(600);
    p.upgrade = vec![
        UpgradeRule::ProductCode {
            product_code: "{23170F69-40C1-2702-2301-000001000000}".into(),
            description: Some("Remove 7-Zip 23.01".into()),
        },
        UpgradeRule::Name {
            name: "7-Zip".into(),
            name_match: NameMatch::Contains,
            application_type: ApplicationType::Msi,
            older_than: Some("24.09".into()),
            exe_arguments: None,
            description: None,
        },
        UpgradeRule::Name {
            name: "7-Zip".into(),
            name_match: NameMatch::Exact,
            application_type: ApplicationType::All,
            older_than: None,
            exe_arguments: Some("/S".into()),
            description: Some("Remove 7-Zip by name, MSI or EXE".into()),
        },
    ];
    let mut pre = Action::command(
        Phase::Pre,
        "Uninstall-ADTApplication",
        "Remove EXE-installed 7-Zip",
    )
    .with("Name", "7-Zip")
    .with("NameMatch", "Contains")
    .with("ApplicationType", "EXE")
    .with("ArgumentList", "/S");
    pre.continue_on_error = true;
    p.install.push(pre);
    p.install.push(
        Action::command(Phase::Main, "Start-ADTMsiProcess", "Install the MSI")
            .with("Action", "Install")
            .with("FilePath", "7z2409-x64.msi")
            .with(
                "AdditionalArgumentList",
                ParamValue::Array(vec!["ALLUSERS=1".into()]),
            ),
    );
    p.install.push(Action {
        description: Some("Associate archive types".into()),
        phase: Phase::Post,
        condition: Some("Test-Path -LiteralPath \"$($adtSession.DirSupportFiles)\\assoc.reg\"".into()),
        script: Some("$assoc = Join-Path -Path $adtSession.DirSupportFiles -ChildPath 'assoc.reg'\nStart-ADTProcess -FilePath 'reg.exe' -ArgumentList \"import `\"$assoc`\"\"".into()),
        ..Action::default()
    });
    let mut disabled = Action::command(Phase::Post, "Remove-ADTFile", "Old shortcut")
        .with("Path", "$envCommonDesktop\\7-Zip.lnk");
    disabled.enabled = false;
    p.install.push(disabled);
    p.uninstall.push(
        Action::command(
            Phase::Main,
            "Start-ADTMsiProcess",
            "Uninstall by product code",
        )
        .with("Action", "Uninstall")
        .with("ProductCode", "{23170F69-40C1-2702-2409-000001000000}"),
    );
    p
}

#[test]
fn seven_zip_matches_golden() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let template =
        std::fs::read_to_string(dir.join("fixtures/psadt-4.1.8-Invoke-AppDeployToolkit.ps1"))
            .unwrap();
    let cat = adtwrap_catalog::get_or_latest("4.1.8");
    let out = script::render(
        &template,
        &project(),
        cat,
        &ScriptOptions {
            date: "2026-10-17",
            generator: "adtwrap test",
        },
    )
    .unwrap();

    // The parts of the template adtwrap must not touch.
    for keep in [
        "## MARK: Initialization",
        "Open-ADTSession @adtSession @iadtParams -PassThru",
        "Close-ADTSession -ExitCode 60001",
        "DeployAppScriptVersion = '4.1.8'",
    ] {
        assert!(out.text.contains(keep), "lost `{keep}`");
    }
    assert!(out.text.contains("[System.String]$DeployMode = 'Silent',"));
    assert!(out.text.contains("NoOobeDetection = $true"));
    assert!(
        !out.text
            .contains("UseDefaultMsi)\r\n    {\r\n        $ExecuteDefaultMSISplat"),
        "zero-config MSI blocks are replaced"
    );
    let install = out.spans.iter().find(|s| s.id == "install[1]").unwrap();
    let lines: Vec<&str> = out.text.lines().collect();
    assert!(
        lines[install.end - 1].contains("Start-ADTMsiProcess -Action 'Install'"),
        "{install:?}"
    );

    let golden = dir.join("golden/7zip.ps1");
    if std::env::var_os("ADTWRAP_BLESS").is_some() {
        std::fs::write(&golden, &out.text).unwrap();
    }
    let expected = std::fs::read_to_string(&golden)
        .expect("run once with ADTWRAP_BLESS=1 to create the golden file");
    assert_eq!(
        out.text, expected,
        "generated script changed; review and re-bless"
    );
}

/// The generated script must parse as PowerShell.
#[cfg(windows)]
#[test]
fn generated_script_parses() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let template =
        std::fs::read_to_string(dir.join("fixtures/psadt-4.1.8-Invoke-AppDeployToolkit.ps1"))
            .unwrap();
    let cat = adtwrap_catalog::get_or_latest("4.1.8");
    let out = script::render(
        &template,
        &project(),
        cat,
        &ScriptOptions {
            date: "2026-10-17",
            generator: "t",
        },
    )
    .unwrap();
    let detect = adtwrap_gen::detect::render(
        &{
            let mut p = project();
            p.detection.push(DetectionRule::Msi {
                product_code: "{23170F69-40C1-2702-2409-000001000000}".into(),
                version: Some("24.09".into()),
                op: VersionOp::GreaterThanOrEqual,
            });
            p.detection.push(DetectionRule::Registry {
                hive: "HKLM".into(),
                key: r"SOFTWARE\7-Zip".into(),
                value: Some("Path".into()),
                check: RegistryCheck::Exists,
                data: None,
                wow6432: true,
            });
            p.detection.push(DetectionRule::File {
                path: "%ProgramFiles%\\7-Zip".into(),
                file: "7zFM.exe".into(),
                check: FileCheck::Version(VersionOp::GreaterThanOrEqual),
                value: Some("24.9".into()),
                wow6432: false,
            });
            p
        },
        "t",
    );
    let tmp = tempfile::tempdir().unwrap();
    for (name, text) in [
        ("Invoke-AppDeployToolkit.ps1", out.text.as_str()),
        ("Detect.ps1", detect.as_str()),
    ] {
        let path = tmp.path().join(name);
        std::fs::write(&path, text).unwrap();
        let cmd = format!(
            "$e=$null; [void][System.Management.Automation.Language.Parser]::ParseFile('{}', [ref]$null, [ref]$e); if ($e) {{ $e | ForEach-Object {{ $_.ToString() }}; exit 1 }}",
            path.display()
        );
        let res = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", &cmd])
            .output()
            .unwrap();
        assert!(
            res.status.success(),
            "{name} does not parse:\n{}",
            String::from_utf8_lossy(&res.stdout)
        );
    }
}
