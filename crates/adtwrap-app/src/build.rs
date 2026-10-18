//! Building a release: `Release\PSADT`, `Release\Detection` and the documents.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use adtwrap_core::{ProjectDir, is_housekeeping};
use adtwrap_gen::docs::{self, DocsInfo};
use adtwrap_gen::{ScriptOptions, psd1};
use adtwrap_psadt::{Source, Toolkit};
use adtwrap_types::{DeploymentKind, Diagnostic, ParamValue, Project};
use adtwrap_workspace::package::{CHANGELOG, NOTES};
use adtwrap_workspace::settings::{Features, PsadtSource};
use adtwrap_workspace::{Company, PackagePath, Settings};
use serde::Serialize;

use crate::{Env, Error, Log, Result, io};

/// Files a template or the toolkit carries that never belong in a package.
/// `Release.adtwrap-report.json`: the report's inputs from the last build.
pub(crate) const REPORT_INFO: &str = ".adtwrap-report.json";

const BOOKKEEPING: &[&str] = &[
    "template.toml",
    "README-TEMPLATE.md",
    ".adtwrap-toolkit.json",
    "Add Setup Files Here.txt",
    "Add Supporting Files Here.txt",
];

#[derive(Debug, Clone, Default)]
pub struct BuildOptions {
    /// PSADT version; defaults to the setting.
    pub psadt_version: Option<String>,
    /// Overrides the PSADT source setting.
    pub source: Option<PsadtSource>,
    /// One line for the changelog; a default line is written when empty.
    pub change_note: Option<String>,
    /// Sign the generated scripts; `None` follows the company's code signing setting.
    pub sign: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BuildReport {
    pub release: PathBuf,
    pub package_name: String,
    pub psadt_version: String,
    pub psadt_source: String,
    pub template: String,
    pub warnings: Vec<Diagnostic>,
}

#[derive(Serialize)]
struct Manifest<'a> {
    schema: u32,
    generator: &'a str,
    built: &'a str,
    built_at: &'a str,
    packager: &'a str,
    machine: &'a str,
    package_name: &'a str,
    app: &'a adtwrap_types::App,
    psadt: &'a Toolkit,
    template: &'a str,
    commands: BTreeMap<&'static str, String>,
    detection: &'a [adtwrap_types::DetectionRule],
    detection_script: &'a str,
    warnings: Vec<String>,
    files: Vec<ManifestFile>,
}

#[derive(Serialize)]
struct ManifestFile {
    path: String,
    size: u64,
}

pub fn build(
    settings: &Settings,
    company: &Company,
    project_dir: &Path,
    opts: &BuildOptions,
    env: &Env,
    log: Log<'_>,
) -> Result<BuildReport> {
    let pd = ProjectDir::open(project_dir)?;
    let project = &pd.project;
    let package = PackagePath::from_project_dir(&company.root, &pd.root).ok_or_else(|| {
        Error::Other(format!(
            "{} is not a Project folder inside {}",
            pd.root.display(),
            company.root.display()
        ))
    })?;

    let version = opts
        .psadt_version
        .clone()
        .unwrap_or_else(|| settings.psadt.default_version.clone());
    let catalog = adtwrap_catalog::get_or_latest(&version);
    let mut diags =
        adtwrap_core::validate::validate(project, catalog, &pd.root, &pd.package_files());
    let errors: Vec<Diagnostic> = diags.iter().filter(|d| d.is_error()).cloned().collect();
    if !errors.is_empty() {
        return Err(Error::Invalid(errors.len(), errors));
    }

    // 1. The toolkit.
    let source = match opts.source.unwrap_or(settings.psadt.source) {
        PsadtSource::Auto => Source::Auto,
        PsadtSource::LocalModule => Source::LocalModule,
        PsadtSource::Download => Source::Download,
    };
    let cache = crate::cache_dir(settings);
    if adtwrap_psadt::cached(&cache, &version).is_none() {
        log(&format!("acquiring PSAppDeployToolkit {version}..."));
    }
    let toolkit = adtwrap_psadt::acquire(&version, source, &cache, &env.date)?;
    log(&format!(
        "PSAppDeployToolkit {} ({}, signed by {})",
        toolkit.version,
        toolkit.source,
        toolkit.signer.as_deref().unwrap_or("unknown")
    ));

    // 2. Release\PSADT from scratch.
    let release = package.release_psadt();
    if release.exists() {
        std::fs::remove_dir_all(&release).map_err(io(&release))?;
    }
    copy_toolkit(&toolkit.dir, &release)?;

    // 3. The company template, overlaid.
    let template_name = project
        .template
        .clone()
        .or_else(|| company.config.default_template.clone())
        .unwrap_or_else(|| "builtin".into());
    if template_name != "builtin" {
        let dir = company.template_dir(&template_name).ok_or_else(|| {
            Error::Other(format!(
                "template `{template_name}` is not in {}",
                company.templates_dir().display()
            ))
        })?;
        overlay_template(&template_name, &dir, &toolkit, &release)?;
        log(&format!("template {template_name} overlaid"));
    }

    // 4. The script, spliced into whatever skeleton is now in place.
    let script_path = release.join("Invoke-AppDeployToolkit.ps1");
    let skeleton = std::fs::read_to_string(&script_path).map_err(io(&script_path))?;
    let script = adtwrap_gen::script::render(
        &skeleton,
        project,
        catalog,
        &ScriptOptions {
            date: &env.date,
            generator: &env.generator,
        },
    )?;
    write_text(&script_path, &script.text)?;
    log("wrote Invoke-AppDeployToolkit.ps1");

    // 5. config.psd1 and strings.
    let changed = patch_config(company, project, &pd.root, &release, &mut diags)?;
    log(&format!("config.psd1: {changed} value(s) set"));
    if let Some(message) = project
        .behaviour
        .custom_message
        .as_deref()
        .filter(|m| !m.is_empty())
    {
        let n = patch_strings(&release, message)?;
        log(&format!("welcome message written to {n} strings file(s)"));
    }

    // 6. The project's own files.
    for (from, to) in [
        (pd.files_dir(), release.join("Files")),
        (pd.support_files_dir(), release.join("SupportFiles")),
    ] {
        if from.is_dir() {
            copy_tree(&from, &to)?;
        }
    }
    let n_files = pd.package_files().len();
    log(&format!("copied {n_files} file(s) from the project"));

    // 7. Detection and manifest.
    let package_name = adtwrap_gen::package_name(&settings.package_pattern, &project.app);
    let detect_name = detect_script_name(project);
    let detection_dir = package.release_detection();
    std::fs::create_dir_all(&detection_dir).map_err(io(&detection_dir))?;
    write_text(
        &detection_dir.join(&detect_name),
        &adtwrap_gen::detect::render(project, &env.generator),
    )?;
    // 7a. The Configuration Manager script, when SCCM is in use.
    let sccm_dir = package.release().join("SCCM");
    if sccm_dir.exists() {
        std::fs::remove_dir_all(&sccm_dir).map_err(io(&sccm_dir))?;
    }
    if settings.features.sccm {
        std::fs::create_dir_all(&sccm_dir).map_err(io(&sccm_dir))?;
        write_text(
            &sccm_dir.join(crate::publish::SCCM_SCRIPT),
            &crate::publish::sccm_script(settings, company, project, env),
        )?;
        log("wrote SCCM\\Publish-SCCM.ps1");
    }
    // 7a2. The Workspace ONE detection script, which answers with its exit code.
    let ws1_dir = package.release_workspaceone();
    let ws1_detect = ws1_detect_script_name(project);
    if ws1_dir.exists() {
        std::fs::remove_dir_all(&ws1_dir).map_err(io(&ws1_dir))?;
    }
    if settings.features.workspaceone {
        std::fs::create_dir_all(&ws1_dir).map_err(io(&ws1_dir))?;
        write_text(
            &ws1_dir.join(&ws1_detect),
            &adtwrap_gen::detect::render_with(
                project,
                &env.generator,
                adtwrap_gen::detect::Style::ExitCode,
            ),
        )?;
        log(&format!("wrote WorkspaceONE\\{ws1_detect}"));
    }

    // 7b. Signatures, before the manifest and the Intune and Workspace ONE packages take in
    // the files.
    if opts.sign.unwrap_or_else(|| crate::sign::enabled(company)) {
        let mut files = crate::sign::to_sign(&release);
        files.push(detection_dir.join(&detect_name));
        for script in [
            sccm_dir.join(crate::publish::SCCM_SCRIPT),
            ws1_dir.join(&ws1_detect),
        ] {
            if script.is_file() {
                files.push(script);
            }
        }
        crate::sign::sign(company, &files, log)?;
    }
    let warnings: Vec<String> = diags.iter().map(ToString::to_string).collect();
    let manifest = Manifest {
        schema: 1,
        generator: &env.generator,
        built: &env.date,
        built_at: &env.datetime,
        packager: &env.user,
        machine: &env.machine,
        package_name: &package_name,
        app: &project.app,
        psadt: &toolkit,
        template: &template_name,
        commands: DeploymentKind::ALL
            .iter()
            .map(|k| {
                (
                    k.key(),
                    adtwrap_gen::commands::line(*k, project.deployment.deploy_mode),
                )
            })
            .collect(),
        detection: &project.detection,
        detection_script: &detect_name,
        warnings: warnings.clone(),
        files: list_files(&release),
    };
    let manifest_path = detection_dir.join(adtwrap_workspace::index::MANIFEST);
    std::fs::write(
        &manifest_path,
        serde_json::to_string_pretty(&manifest).expect("manifest serialises"),
    )
    .map_err(io(&manifest_path))?;
    log(&format!("wrote Detection\\{detect_name} and the manifest"));

    // 7c. The Intune package, when Intune is in use.
    let intune_dir = package.release_intune();
    if intune_dir.exists() {
        std::fs::remove_dir_all(&intune_dir).map_err(io(&intune_dir))?;
    }
    if settings.features.intune {
        let out = intune_dir.join(format!("{package_name}.intunewin"));
        let p = adtwrap_intune::pack(&release, "Invoke-AppDeployToolkit.exe", &out)
            .map_err(|e| Error::Other(format!("Intune package: {e}")))?;
        log(&format!(
            "wrote Intune\\{} ({} KB)",
            out.file_name().unwrap_or_default().to_string_lossy(),
            p.size / 1024
        ));
    }

    // 7c2. The Workspace ONE package: Release\PSADT zipped, the launcher at its root. It is
    // written straight to the file, never held in memory.
    let ws1_zip = format!("{package_name}.zip");
    if settings.features.workspaceone {
        let out = ws1_dir.join(&ws1_zip);
        let file = std::fs::File::create(&out).map_err(io(&out))?;
        let size = adtwrap_intune::zip_folder_to(&release, std::io::BufWriter::new(file))
            .map_err(|e| Error::Other(format!("Workspace ONE package: {e}")))?
            .into_inner()
            .map_err(|e| Error::Other(format!("{}: {}", out.display(), e.error())))?
            .metadata()
            .map_err(io(&out))?
            .len();
        log(&format!(
            "wrote WorkspaceONE\\{ws1_zip} ({} KB)",
            size / 1024
        ));
    }

    // 8. Documentation.
    let features: Features = settings.features;
    let info = DocsInfo {
        package_name: package_name.clone(),
        date: env.date.clone(),
        packager: env.user.clone(),
        machine: env.machine.clone(),
        generator: env.generator.clone(),
        psadt_version: toolkit.version.clone(),
        psadt_source: toolkit.source.clone(),
        template: template_name.clone(),
        intune: features.intune,
        sccm: features.sccm,
        workspaceone: features.workspaceone,
        content_share: company.config.sccm.content_share.clone(),
        intunewin: format!("{package_name}.intunewin"),
        workspaceone_zip: ws1_zip,
        workspaceone_detect: ws1_detect,
        detect_script: detect_name.clone(),
        log_path: config_value(company, project, "Toolkit", "LogPath")
            .unwrap_or_else(|| r"C:\Windows\Logs\Software".into()),
        warnings: warnings.clone(),
        tests: read_tests(&package),
    };
    let docs_dir = package.documentation();
    std::fs::create_dir_all(&docs_dir).map_err(io(&docs_dir))?;
    // What the report needs, so a test run can refresh it without a new build.
    let report_info = package.release().join(REPORT_INFO);
    write_text(
        &report_info,
        &serde_json::to_string_pretty(&info).expect("report info serialises"),
    )?;
    write_text(
        &docs_dir.join("README-DEPLOY.md"),
        &docs::readme_deploy(project, &info)?,
    )?;
    write_text(
        &docs_dir.join("PACKAGING-REPORT.md"),
        &docs::packaging_report(project, &info)?,
    )?;
    let notes = docs_dir.join(NOTES);
    if !notes.exists() {
        write_text(&notes, docs::NOTES_TEMPLATE)?;
    }
    let changelog = docs_dir.join(CHANGELOG);
    let note = opts
        .change_note
        .clone()
        .unwrap_or_else(|| format!("Built with PSAppDeployToolkit {}.", toolkit.version));
    let entry = docs::changelog_entry(project, &env.date, &env.user, &[note]);
    let existing = std::fs::read_to_string(&changelog).ok();
    write_text(
        &changelog,
        &docs::prepend_changelog(existing.as_deref(), &project.app.name, &entry),
    )?;
    log("wrote README-DEPLOY.md, PACKAGING-REPORT.md and the changelog entry");

    crate::new::update_index(company, &package);

    Ok(BuildReport {
        release: package.release(),
        package_name,
        psadt_version: toolkit.version,
        psadt_source: toolkit.source,
        template: template_name,
        warnings: diags,
    })
}

pub(crate) fn write_text(path: &Path, text: &str) -> Result<()> {
    std::fs::write(path, text).map_err(io(path))
}

fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    copy_filtered(from, to, |_| false)
}

/// Copies the verified toolkit into `Release\PSADT`, leaving out what no client uses: the
/// ADMX template (for Group Policy admins), the `New-ADTTemplate` frontends, debug symbols
/// and the PowerShellGet bookkeeping. `COPYING.Lesser`, the certificate and the culture
/// folders under `lib` stay.
fn copy_toolkit(from: &Path, to: &Path) -> Result<()> {
    copy_filtered(from, to, is_client_unused)
}

/// Whether `rel` (relative to the toolkit folder) is left out of `Release\PSADT`.
pub(crate) fn is_client_unused(rel: &Path) -> bool {
    let parts: Vec<String> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().to_ascii_lowercase())
        .collect();
    let [module, rest @ ..] = parts.as_slice() else {
        return false;
    };
    if module != "psappdeploytoolkit" {
        return false;
    }
    match rest {
        // ADMX moves to opt\ADMX in 4.2.
        [dir, ..] if dir == "admx" || dir == "frontend" => true,
        [opt, dir, ..] if opt == "opt" && dir == "admx" => true,
        [file] => file == "!readme.txt" || file == "psgetmoduleinfo.xml",
        [lib, .., file] => lib == "lib" && file.ends_with(".pdb"),
        [] => false,
    }
}

fn copy_filtered(from: &Path, to: &Path, skip: impl Fn(&Path) -> bool) -> Result<()> {
    let walk = walkdir::WalkDir::new(from).into_iter().filter_entry(|e| {
        e.path()
            .strip_prefix(from)
            .map_or(true, |rel| rel.as_os_str().is_empty() || !skip(rel))
    });
    for entry in walk {
        let entry = entry.map_err(|e| Error::Other(e.to_string()))?;
        let rel = entry
            .path()
            .strip_prefix(from)
            .expect("under the walk root");
        let dest = to.join(rel);
        let name = entry.file_name().to_string_lossy();
        if entry.file_type().is_dir() {
            std::fs::create_dir_all(&dest).map_err(io(&dest))?;
        } else if !BOOKKEEPING.contains(&name.as_ref()) && !is_housekeeping(entry.path()) {
            std::fs::copy(entry.path(), &dest).map_err(io(entry.path()))?;
        }
    }
    Ok(())
}

/// Whether `rel` (relative to the toolkit folder) is part of the signed toolkit that
/// [`adtwrap_psadt::acquire`] verified: the module folder and the launcher. A template may
/// change the script skeleton, config, strings, assets and extensions, never these.
pub(crate) fn is_verified_toolkit_file(rel: &Path) -> bool {
    let mut parts = rel.components();
    let Some(first) = parts.next() else {
        return false;
    };
    let first = first.as_os_str().to_string_lossy();
    if parts.next().is_some() {
        first.eq_ignore_ascii_case("PSAppDeployToolkit")
    } else {
        first.eq_ignore_ascii_case("Invoke-AppDeployToolkit.exe")
    }
}

/// Copies a company template over the toolkit in `release`. Files of the verified toolkit
/// are never taken from the template: a template may carry them (a copy of a whole
/// `New-ADTTemplate` folder does), but only byte for byte as verified, else the build stops.
fn overlay_template(name: &str, dir: &Path, toolkit: &Toolkit, release: &Path) -> Result<()> {
    let files: Vec<walkdir::DirEntry> = walkdir::WalkDir::new(dir)
        .into_iter()
        .collect::<std::result::Result<_, _>>()
        .map_err(|e| Error::Other(e.to_string()))?;
    let mut replaced = Vec::new();
    for entry in &files {
        let rel = entry.path().strip_prefix(dir).expect("under the walk root");
        if entry.file_type().is_dir() || !is_verified_toolkit_file(rel) {
            continue;
        }
        let ours = std::fs::read(toolkit.dir.join(rel)).ok();
        let theirs = std::fs::read(entry.path()).map_err(io(entry.path()))?;
        if ours.as_deref() != Some(theirs.as_slice()) {
            replaced.push(rel.display().to_string());
        }
    }
    if !replaced.is_empty() {
        return Err(Error::Other(format!(
            "template `{name}` would replace files of the verified PSAppDeployToolkit {}: {}. \
             Remove the PSAppDeployToolkit folder and Invoke-AppDeployToolkit.exe from the \
             template; adtwrap adds the verified toolkit itself.",
            toolkit.version,
            replaced.join(", ")
        )));
    }
    for entry in &files {
        let rel = entry.path().strip_prefix(dir).expect("under the walk root");
        let dest = release.join(rel);
        let name = entry.file_name().to_string_lossy();
        if entry.file_type().is_dir() {
            std::fs::create_dir_all(&dest).map_err(io(&dest))?;
        } else if !is_verified_toolkit_file(rel)
            && !BOOKKEEPING.contains(&name.as_ref())
            && !is_housekeeping(entry.path())
        {
            std::fs::copy(entry.path(), &dest).map_err(io(entry.path()))?;
        }
    }
    Ok(())
}

/// `Detect-<name>.ps1` in `Release\Detection`.
pub(crate) fn detect_script_name(project: &Project) -> String {
    format!(
        "Detect-{}.ps1",
        adtwrap_gen::package_name("{name}", &project.app)
    )
}

/// `Detect-<name>-WS1.ps1` in `Release\WorkspaceONE`.
pub(crate) fn ws1_detect_script_name(project: &Project) -> String {
    format!(
        "Detect-{}-WS1.ps1",
        adtwrap_gen::package_name("{name}", &project.app)
    )
}

fn list_files(root: &Path) -> Vec<ManifestFile> {
    let mut out: Vec<ManifestFile> = walkdir::WalkDir::new(root)
        .into_iter()
        .filter_map(std::result::Result::ok)
        .filter(|e| e.file_type().is_file())
        .map(|e| ManifestFile {
            path: e
                .path()
                .strip_prefix(root)
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
            size: e.metadata().map_or(0, |m| m.len()),
        })
        .collect();
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

/// The value a key ends up with: project `[config]`, else the company's defaults.
pub(crate) fn config_value(
    company: &Company,
    project: &Project,
    section: &str,
    key: &str,
) -> Option<String> {
    project
        .config
        .get(section)
        .and_then(|s| s.get(key))
        .or_else(|| company.config.config.get(section).and_then(|s| s.get(key)))
        .and_then(|v| {
            v.as_str().map(|s| {
                s.replace("$envWinDir", r"C:\Windows")
                    .replace("$envProgramData", r"C:\ProgramData")
            })
        })
}

/// Writes company defaults, branding and the project's `[config]` into `config.psd1`.
fn patch_config(
    company: &Company,
    project: &Project,
    project_root: &Path,
    release: &Path,
    diags: &mut Vec<Diagnostic>,
) -> Result<usize> {
    let path = release.join("Config").join("config.psd1");
    let mut text = std::fs::read_to_string(&path).map_err(io(&path))?;
    let mut values: Vec<(String, String, String, String)> = Vec::new(); // section, key, literal, origin

    if let Some(name) = &company.config.company_name {
        values.push((
            "Toolkit".into(),
            "CompanyName".into(),
            psd1::literal(&ParamValue::from(name.as_str())),
            "company".into(),
        ));
    }
    if let Some(accent) = &company.config.branding.accent_color {
        let hex = accent.trim_start_matches('#');
        if hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
            values.push((
                "UI".into(),
                "FluentAccentColor".into(),
                format!("0xFF{}", hex.to_ascii_uppercase()),
                "company".into(),
            ));
        } else {
            diags.push(Diagnostic::warning(
                "company.branding.accent_color",
                format!("`{accent}` is not a colour like #0B5CAD"),
            ));
        }
    }

    // Branding images: the company's, else the application's own icon for the logo.
    let assets = release.join("Assets");
    let image = |key: &str,
                 src: Option<PathBuf>,
                 origin: &str,
                 values: &mut Vec<(String, String, String, String)>|
     -> Result<()> {
        let Some(src) = src.filter(|p| p.is_file()) else {
            return Ok(());
        };
        let name = src
            .file_name()
            .expect("a file")
            .to_string_lossy()
            .into_owned();
        std::fs::create_dir_all(&assets).map_err(io(&assets))?;
        std::fs::copy(&src, assets.join(&name)).map_err(io(&src))?;
        values.push((
            "Assets".into(),
            key.into(),
            psd1::literal(&ParamValue::from(format!("..\\Assets\\{name}"))),
            origin.into(),
        ));
        Ok(())
    };
    let b = &company.config.branding;
    let app_icon = project
        .app
        .icon
        .as_deref()
        .and_then(|i| adtwrap_core::join_inside(project_root, i));
    let logo = b
        .icon
        .as_ref()
        .and_then(|i| company.asset(i))
        .filter(|p| p.is_file());
    let from_app = logo.is_none();
    image(
        "Logo",
        logo.or_else(|| app_icon.clone()),
        if from_app {
            "application icon"
        } else {
            "company"
        },
        &mut values,
    )?;
    let dark = b
        .icon_dark
        .as_ref()
        .and_then(|i| company.asset(i))
        .filter(|p| p.is_file());
    let dark_from_app = dark.is_none() && b.icon.is_none();
    image(
        "LogoDark",
        dark.or_else(|| {
            if dark_from_app {
                app_icon.clone()
            } else {
                None
            }
        }),
        "company",
        &mut values,
    )?;
    image(
        "Banner",
        b.banner.as_ref().and_then(|i| company.asset(i)),
        "company",
        &mut values,
    )?;

    for (origin, table) in [
        ("company", &company.config.config),
        ("project", &project.config),
    ] {
        for (section, keys) in table {
            for (key, value) in keys {
                values.push((
                    section.clone(),
                    key.clone(),
                    psd1::literal(value),
                    origin.into(),
                ));
            }
        }
    }

    let mut n = 0;
    for (section, key, literal, origin) in values {
        if psd1::set(&mut text, &section, &key, &literal) {
            n += 1;
        } else {
            diags.push(Diagnostic::warning(
                format!("config.{section}.{key}"),
                format!("config.psd1 has no {section}.{key}; the {origin} value was not written"),
            ));
        }
    }
    write_text(&path, &text)?;
    Ok(n)
}

/// The welcome dialog's custom message, in every strings file that has the key.
fn patch_strings(release: &Path, message: &str) -> Result<usize> {
    let literal = psd1::literal(&ParamValue::from(message));
    let mut n = 0;
    for entry in walkdir::WalkDir::new(release.join("Strings"))
        .into_iter()
        .filter_map(std::result::Result::ok)
    {
        if entry.file_name() != "strings.psd1" {
            continue;
        }
        let mut text = std::fs::read_to_string(entry.path()).map_err(io(entry.path()))?;
        if psd1::set(&mut text, "CloseAppsPrompt", "CustomMessage", &literal) {
            write_text(entry.path(), &text)?;
            n += 1;
        }
    }
    Ok(n)
}

/// Test runs recorded by the runner in `Documentation\test-runs.json`.
pub(crate) fn read_tests(package: &PackagePath) -> Vec<docs::TestRun> {
    std::fs::read_to_string(package.documentation().join("test-runs.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    /// A verified toolkit, a release copied from it and a template folder.
    fn setup() -> (tempfile::TempDir, Toolkit, PathBuf, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let kit = tmp.path().join("toolkit");
        write(&kit.join("Invoke-AppDeployToolkit.ps1"), "skeleton");
        write(&kit.join("Invoke-AppDeployToolkit.exe"), "launcher");
        write(
            &kit.join(r"PSAppDeployToolkit\PSAppDeployToolkit.psm1"),
            "module",
        );
        write(&kit.join(r"Config\config.psd1"), "config");
        let release = tmp.path().join("release");
        copy_tree(&kit, &release).unwrap();
        let template = tmp.path().join("template");
        write(
            &template.join("Invoke-AppDeployToolkit.ps1"),
            "company skeleton",
        );
        write(&template.join(r"Config\config.psd1"), "company config");
        let toolkit = Toolkit {
            version: "4.1.8".into(),
            dir: kit,
            source: "local module".into(),
            signer: None,
            sha256: None,
            acquired: "2026-10-18".into(),
        };
        (tmp, toolkit, release, template)
    }

    #[test]
    fn template_overlays_its_own_files() {
        let (_tmp, toolkit, release, template) = setup();
        // An unchanged copy of the toolkit's files is allowed and left as it was.
        write(&template.join("Invoke-AppDeployToolkit.exe"), "launcher");
        write(
            &template.join(r"PSAppDeployToolkit\PSAppDeployToolkit.psm1"),
            "module",
        );
        write(
            &template.join(r"PSAppDeployToolkit.Extensions\Contoso.psm1"),
            "extension",
        );
        overlay_template("contoso", &template, &toolkit, &release).unwrap();
        let read = |rel: &str| std::fs::read_to_string(release.join(rel)).unwrap();
        assert_eq!(read("Invoke-AppDeployToolkit.ps1"), "company skeleton");
        assert_eq!(read(r"Config\config.psd1"), "company config");
        assert_eq!(
            read(r"PSAppDeployToolkit.Extensions\Contoso.psm1"),
            "extension"
        );
        assert_eq!(
            read(r"PSAppDeployToolkit\PSAppDeployToolkit.psm1"),
            "module"
        );
    }

    #[test]
    fn release_leaves_out_what_no_client_uses() {
        let tmp = tempfile::tempdir().unwrap();
        let kit = tmp.path().join("toolkit");
        let dropped = [
            r"PSAppDeployToolkit\ADMX\PSAppDeployToolkit.admx",
            r"PSAppDeployToolkit\ADMX\en-US\PSAppDeployToolkit.adml",
            r"PSAppDeployToolkit\opt\ADMX\PSAppDeployToolkit.admx",
            r"PSAppDeployToolkit\Frontend\v3\Deploy-Application.exe",
            r"PSAppDeployToolkit\Frontend\v4\Invoke-AppDeployToolkit.ps1",
            r"PSAppDeployToolkit\lib\PSADT.pdb",
            r"PSAppDeployToolkit\lib\PSADT.ClientServer.Client.PDB",
            r"PSAppDeployToolkit\!README.txt",
            r"PSAppDeployToolkit\PSGetModuleInfo.xml",
        ];
        let kept = [
            "Invoke-AppDeployToolkit.exe",
            "Invoke-AppDeployToolkit.ps1",
            r"Config\config.psd1",
            r"Strings\sv\strings.psd1",
            r"PSAppDeployToolkit\PSAppDeployToolkit.psm1",
            r"PSAppDeployToolkit\PSAppDeployToolkit.psd1",
            r"PSAppDeployToolkit\PSAppDeployToolkit.cer",
            r"PSAppDeployToolkit\COPYING.Lesser",
            r"PSAppDeployToolkit\lib\PSADT.dll",
            r"PSAppDeployToolkit\lib\sv-SE\iNKORE.UI.WPF.Modern.Controls.resources.dll",
            // Only the module's own folders are pruned.
            r"Files\ADMX\policy.admx",
            r"SupportFiles\debug.pdb",
        ];
        for rel in dropped.iter().chain(&kept) {
            write(&kit.join(rel), "x");
        }
        let release = tmp.path().join("release");
        copy_toolkit(&kit, &release).unwrap();
        for rel in dropped {
            assert!(!release.join(rel).exists(), "{rel} was copied");
        }
        for rel in kept {
            assert!(release.join(rel).is_file(), "{rel} is missing");
        }
        for dir in [r"PSAppDeployToolkit\ADMX", r"PSAppDeployToolkit\Frontend"] {
            assert!(!release.join(dir).exists(), "{dir} was created");
        }
    }

    #[test]
    fn template_cannot_replace_the_verified_toolkit() {
        for (rel, text) in [
            (r"PSAppDeployToolkit\PSAppDeployToolkit.psm1", "tampered"),
            (r"psappdeploytoolkit\Extra.ps1", "added"),
            ("INVOKE-APPDEPLOYTOOLKIT.EXE", "tampered"),
        ] {
            let (_tmp, toolkit, release, template) = setup();
            write(&template.join(rel), text);
            let err = overlay_template("contoso", &template, &toolkit, &release)
                .unwrap_err()
                .to_string();
            assert!(err.contains("verified PSAppDeployToolkit 4.1.8"), "{err}");
            // Nothing was copied, the release still holds the verified files.
            let read = |rel: &str| std::fs::read_to_string(release.join(rel)).unwrap();
            assert_eq!(
                read(r"PSAppDeployToolkit\PSAppDeployToolkit.psm1"),
                "module"
            );
            assert_eq!(read("Invoke-AppDeployToolkit.exe"), "launcher");
            assert_eq!(read("Invoke-AppDeployToolkit.ps1"), "skeleton");
        }
    }
}
