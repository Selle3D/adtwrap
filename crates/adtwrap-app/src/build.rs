//! Building a release: `Release\PSADT`, `Release\Detection` and the documents.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use adtwrap_core::{Inside, ProjectDir, is_housekeeping};
use adtwrap_gen::docs::{self, DocsInfo};
use adtwrap_gen::{FieldSpan, ScriptOptions, psd1};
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
    adtwrap_types::TEMPLATE_FILE,
    "README-TEMPLATE.md",
    ".adtwrap-toolkit.json",
    "Add Setup Files Here.txt",
    "Add Supporting Files Here.txt",
];

/// Whether `path` is bookkeeping or housekeeping, left out of every copy by its name.
fn is_bookkeeping(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|n| BOOKKEEPING.contains(&n.to_string_lossy().as_ref()))
        || is_housekeeping(path)
}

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
    /// The SignServer sign-in for this build, when the company signs with SignServer.
    pub sign_in: Option<crate::sign::Login>,
}

/// Logged when a build for Configuration Manager leaves the detection script unsigned.
pub const UNSIGNED_SCCM_DETECTION: &str = "warning: the detection script is not signed, and Configuration Manager's default client settings only run signed PowerShell, so detection fails with 0x87d00327 and the install never starts; set up signing for the company, or set the PowerShell execution policy in the client settings (Computer Agent) to Bypass";

#[derive(Debug, Clone, Serialize)]
pub struct BuildReport {
    pub release: PathBuf,
    pub package_name: String,
    pub psadt_version: String,
    pub psadt_source: String,
    pub template: String,
    pub warnings: Vec<Diagnostic>,
}

/// 3: every file of `Release\PSADT` is listed with its SHA-256.
pub(crate) const MANIFEST_SCHEMA: u32 = 3;

#[derive(Serialize)]
struct Manifest<'a> {
    schema: u32,
    generator: &'a str,
    built: &'a str,
    built_at: &'a str,
    packager: &'a str,
    /// The Windows account that built it, from the process token; what four eyes compare.
    account: &'a str,
    machine: &'a str,
    package_name: &'a str,
    app: &'a adtwrap_types::App,
    psadt: &'a Toolkit,
    template: &'a str,
    commands: BTreeMap<&'static str, String>,
    detection: &'a [adtwrap_types::DetectionRule],
    detection_script: &'a str,
    /// [`delivery_sha256`] of the project as it was built.
    delivery_sha256: String,
    /// What the dependencies named by package are in the tools ([`crate::resolved`]).
    dependencies: crate::resolved::Targets,
    warnings: Vec<String>,
    files: Vec<ManifestFile>,
}

/// A file of `Release\PSADT`. Publishing checks the files against these before it copies them.
#[derive(Serialize, serde::Deserialize)]
pub(crate) struct ManifestFile {
    pub path: String,
    pub size: u64,
    #[serde(default)]
    pub sha256: Option<String>,
}

/// The SHA-256 of what the deployment tools are told about `project` beside its files, where
/// it runs on the clients or decides what does: the detection script and rules, Intune's
/// requirement scripts, the account it installs as, the return codes, the requirements, the
/// dependencies and what it supersedes. A publish reads these from `adtwrap.toml`, so the
/// manifest holds this for it to compare with, and an approval covers them. What is only
/// shown (name, description, notes, logo) may be changed without a new build.
pub(crate) fn delivery_sha256(project: &adtwrap_types::Project) -> String {
    #[derive(Serialize)]
    struct Delivery<'a> {
        /// With the variants' rules in it.
        detection_script: String,
        detection: &'a [adtwrap_types::DetectionRule],
        architectures: String,
        deployment: &'a adtwrap_types::Deployment,
        requirements: &'a adtwrap_types::Requirements,
        dependencies: &'a [adtwrap_types::Dependency],
        intune: &'a adtwrap_types::IntuneDelivery,
        configmgr: &'a adtwrap_types::ConfigMgrDelivery,
    }
    let delivery = Delivery {
        detection_script: adtwrap_gen::detect::render(project, ""),
        detection: &project.detection,
        architectures: project.os_architectures().join(","),
        deployment: &project.deployment,
        requirements: &project.requirements,
        dependencies: &project.dependencies,
        intune: &project.intune,
        configmgr: &project.configmgr,
    };
    crate::sha256(&serde_json::to_vec(&delivery).expect("delivery serialises"))
}

/// What [`generate`] made.
pub(crate) struct Generated {
    template: String,
    /// Which lines of the script each step wrote.
    fields: Vec<FieldSpan>,
    /// The script's text.
    script: String,
}

/// Makes `release` (a new folder) of everything in a build but the project's own files and
/// the per-user stub: the toolkit, the company's extensions, the template, the script and
/// the config and strings files. The same project, company, toolkit and `stamp` give the
/// same files, which is how a reviewer finds one that is not from there. `inside` is the folder
/// `release` is in, and nothing is written outside it.
#[allow(clippy::too_many_arguments)]
pub(crate) fn generate(
    company: &Company,
    pd: &ProjectDir,
    catalog: &adtwrap_types::Catalog,
    toolkit: &Toolkit,
    stamp: &ScriptOptions<'_>,
    inside: &Inside,
    release: &Path,
    diags: &mut Vec<Diagnostic>,
    log: Log<'_>,
) -> Result<Generated> {
    let project = &pd.project;
    copy_toolkit(toolkit, inside, release)?;

    // 3. The company's extension module, then its template, laid over the toolkit; a
    // template's own extension module wins over the company's.
    if company.extensions_dir().is_dir() {
        overlay_company_extensions(&company.extensions_dir(), inside, release)?;
        log("company extensions laid over the toolkit's");
    }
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
        overlay_template(&template_name, &dir, toolkit, inside, release)?;
        log(&format!("template {template_name} overlaid"));
    }

    // 4. The script, spliced into whatever skeleton is now in place.
    let script_path = release.join("Invoke-AppDeployToolkit.ps1");
    let skeleton = std::fs::read_to_string(&script_path).map_err(io(&script_path))?;
    let script = adtwrap_gen::script::render(&skeleton, project, catalog, stamp)?;
    write_inside(inside, &script_path, &script.text)?;
    log("wrote Invoke-AppDeployToolkit.ps1");
    // 5. config.psd1 and strings.
    let changed = patch_config(company, project, &pd.root, inside, release, diags)?;
    log(&format!("config.psd1: {changed} value(s) set"));
    if let Some(message) = project
        .behaviour
        .custom_message
        .as_deref()
        .filter(|m| !m.is_empty())
    {
        let n = patch_strings(inside, release, message)?;
        log(&format!("welcome message written to {n} strings file(s)"));
    }
    Ok(Generated {
        template: template_name,
        fields: script.fields,
        script: script.text,
    })
}

/// The files of the project's `Files` and `SupportFiles` that go into a release: the path in
/// `Release\PSADT` and where each is.
pub(crate) fn project_files(pd: &ProjectDir) -> Result<Vec<(PathBuf, PathBuf)>> {
    let mut out = Vec::new();
    for (from, to) in [
        (pd.files_dir(), "Files"),
        (pd.support_files_dir(), "SupportFiles"),
    ] {
        if !from.is_dir() {
            continue;
        }
        for entry in walkdir::WalkDir::new(&from) {
            let entry = entry.map_err(|e| Error::Other(e.to_string()))?;
            refuse_link(&entry)?;
            let rel = entry
                .path()
                .strip_prefix(&from)
                .expect("under the walk root");
            if entry.file_type().is_file() && !is_bookkeeping(rel) {
                out.push((Path::new(to).join(rel), entry.path().to_path_buf()));
            }
        }
    }
    Ok(out)
}

/// The per-user stub's path in `Release\PSADT` and its text, when the project has one.
pub(crate) fn per_user_stub(project: &Project, generator: &str) -> Option<(PathBuf, String)> {
    project.per_user.is_active().then(|| {
        (
            Path::new("Files").join(adtwrap_gen::per_user::stub_name(project)),
            adtwrap_gen::per_user::render(project, generator),
        )
    })
}

pub(crate) fn source(s: PsadtSource) -> Source {
    match s {
        PsadtSource::Auto => Source::Auto,
        PsadtSource::LocalModule => Source::LocalModule,
        PsadtSource::Download => Source::Download,
    }
}

pub fn build(
    settings: &Settings,
    company: &Company,
    project_dir: &Path,
    opts: &BuildOptions,
    env: &Env,
    log: Log<'_>,
) -> Result<BuildReport> {
    let mut settings = crate::effective(settings, company);
    // The version it is built with decides the toolkit's commands too, for a reviewer who
    // makes the build again as well.
    if let Some(v) = &opts.psadt_version {
        settings.psadt.default_version.clone_from(v);
    }
    let settings = &settings;
    let pd = ProjectDir::open(project_dir)?;
    let _lock = crate::hold(&pd.root, env)?;
    let project = &pd.project;
    let package = PackagePath::from_project_dir(&company.root, &pd.root).ok_or_else(|| {
        Error::Other(format!(
            "{} is not a Project folder inside {}",
            pd.root.display(),
            company.root.display()
        ))
    })?;

    let version = settings.psadt.default_version.clone();
    // The toolkit's commands and the company's own functions, as the build will have them.
    let catalog = &crate::catalog_for(settings, company, Some(project));
    let mut diags =
        crate::msi_checks::validate_all(project, catalog, &pd.root, &pd.package_files());
    let errors: Vec<Diagnostic> = diags.iter().filter(|d| d.is_error()).cloned().collect();
    if !errors.is_empty() {
        return Err(Error::Invalid(errors.len(), errors));
    }
    // Said before the work rather than after it.
    if opts.sign.unwrap_or_else(|| crate::sign::enabled(company)) {
        crate::sign::check(company)?;
    }
    // Every installer that goes into the package, hashed and its signature checked.
    let installers = crate::attest::installer_files(&pd.root)?;
    diags.extend(crate::attest::checks(project, &installers));
    diags.extend(crate::prereq::signer_checks(project, &installers));

    // 1. The toolkit.
    let source = source(opts.source.unwrap_or(settings.psadt.source));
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

    // 2. Release\PSADT from scratch. Others can write in the package's folder: a link in it
    // would lead the build to another folder, to empty or to write in with the packager's rights.
    let inside = &package.inside();
    for dir in [
        pd.root.clone(),
        package.release_detection(),
        package.documentation(),
    ] {
        inside.check(&dir).map_err(io(&dir))?;
    }
    let release = package.release_psadt();
    inside.remove_dir_all(&release).map_err(io(&release))?;
    let made = generate(
        company,
        &pd,
        catalog,
        &toolkit,
        &ScriptOptions {
            date: &env.date,
            generator: &env.generator,
        },
        inside,
        &release,
        &mut diags,
        log,
    )?;
    let template_name = made.template;
    // A script step the packager wrote can break the whole script: found here, it names
    // the step instead of failing on every computer the package reaches.
    let problems = parse_problems(&made.script, &made.fields, log);
    if !problems.is_empty() {
        return Err(Error::Other(format!(
            "Invoke-AppDeployToolkit.ps1 does not parse: {}",
            problems.join("; ")
        )));
    }

    // 6. The project's own files.
    for (from, to) in [
        (pd.files_dir(), release.join("Files")),
        (pd.support_files_dir(), release.join("SupportFiles")),
    ] {
        if from.is_dir() {
            copy_tree(inside, &from, inside, &to)?;
        }
    }
    let n_files = pd.package_files().len();
    log(&format!("copied {n_files} file(s) from the project"));
    // 6a. The per-user stub, in Files where Set-ADTActiveSetup looks for it; signed with
    // the rest of Release\PSADT.
    if let Some((rel, text)) = per_user_stub(project, &env.generator) {
        let to = release.join(&rel);
        if let Some(dir) = to.parent() {
            inside.create_dir_all(dir).map_err(io(dir))?;
        }
        write_inside(inside, &to, &text)?;
        log(&format!("wrote {}", rel.display()));
    }

    // 7. Detection and manifest.
    let package_name = adtwrap_gen::package_name(&settings.package_pattern, &project.app);
    let detect_name = detect_script_name(project);
    let detection_dir = package.release_detection();
    inside
        .create_dir_all(&detection_dir)
        .map_err(io(&detection_dir))?;
    // The script of a name the application had before would be left beside this one.
    for old in std::fs::read_dir(&detection_dir)
        .map_err(io(&detection_dir))?
        .flatten()
    {
        let name = old.file_name().to_string_lossy().into_owned();
        if name.starts_with("Detect-") && name.ends_with(".ps1") && name != detect_name {
            std::fs::remove_file(old.path()).map_err(io(&old.path()))?;
        }
    }
    let detect = adtwrap_gen::detect::render_tagged(
        project,
        &env.generator,
        adtwrap_gen::detect::Style::Stdout,
    );
    let detect_path = detection_dir.join(&detect_name);
    write_inside(inside, &detect_path, &detect.text)?;
    // A detection script that does not run makes every installation look failed.
    let problems = parse_problems(&detect.text, &detect.fields, log);
    if !problems.is_empty() {
        return Err(Error::Other(format!(
            "{detect_name} does not parse: {}",
            problems.join("; ")
        )));
    }
    // 7a. The Configuration Manager script, when SCCM is in use.
    let sccm_dir = package.release().join("SCCM");
    inside.remove_dir_all(&sccm_dir).map_err(io(&sccm_dir))?;
    if settings.features.sccm {
        inside.create_dir_all(&sccm_dir).map_err(io(&sccm_dir))?;
        write_inside(
            inside,
            &sccm_dir.join(crate::publish::SCCM_SCRIPT),
            &crate::publish::sccm_script(settings, company, project, env),
        )?;
        log("wrote SCCM\\Publish-SCCM.ps1");
        // Configuration Manager's default client settings run PowerShell AllSigned, so an
        // unsigned detection script fails with 0x87d00327 and the install never starts.
        if !opts.sign.unwrap_or_else(|| crate::sign::enabled(company)) {
            log(UNSIGNED_SCCM_DETECTION);
        }
        if let Err(why) = crate::publish::sccm_folder(company, project) {
            log(&format!(
                "warning: {why}, so the application stays in the Applications root; fix the console folder in the company's Configuration Manager settings"
            ));
        }
        for d in &project.dependencies {
            if d.configmgr_application().is_none()
                && let Some(pkg) = d.package()
                && crate::publish::configmgr_application(settings, company, &pkg).is_none()
            {
                log(&format!(
                    "warning: no package {pkg} was found in the company, so Configuration Manager does not get it as a dependency; name its application under Requirements and dependencies"
                ));
            }
        }
    }
    // 7a2. The Workspace ONE detection script, which answers with its exit code.
    let ws1_dir = package.release_workspaceone();
    let ws1_detect = ws1_detect_script_name(project);
    inside.remove_dir_all(&ws1_dir).map_err(io(&ws1_dir))?;
    if settings.features.workspaceone {
        inside.create_dir_all(&ws1_dir).map_err(io(&ws1_dir))?;
        write_inside(
            inside,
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
        for f in &files {
            inside.check(f).map_err(io(f))?;
        }
        crate::sign::sign(company, &files, opts.sign_in.as_ref(), log)?;
    }
    let warnings: Vec<String> = diags.iter().map(ToString::to_string).collect();
    // The installers were hashed already; their copies in Files are not read again.
    let known_hashes: std::collections::HashMap<String, (u64, String)> = installers
        .iter()
        .filter_map(|f| {
            let size = std::fs::metadata(pd.files_dir().join(&f.file)).ok()?.len();
            Some((
                format!(r"{}\{}", adtwrap_core::FILES_DIR, f.file).to_ascii_lowercase(),
                (size, f.sha256.clone()),
            ))
        })
        .collect();
    let manifest = Manifest {
        schema: MANIFEST_SCHEMA,
        generator: &env.generator,
        built: &env.date,
        built_at: &env.datetime,
        packager: &env.user,
        account: &env.account,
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
        delivery_sha256: delivery_sha256(project),
        dependencies: crate::resolved::now(settings, company, &package, project),
        warnings: warnings.clone(),
        files: list_files(&release, &known_hashes)?,
    };
    let manifest_path = detection_dir.join(adtwrap_workspace::index::MANIFEST);
    write_inside(
        inside,
        &manifest_path,
        &serde_json::to_string_pretty(&manifest).expect("manifest serialises"),
    )?;
    log(&format!("wrote Detection\\{detect_name} and the manifest"));

    // 7c. The Intune package, when Intune is in use. What is uploaded is packed anew from a
    // checked copy (`intune::publish`, `publish::intune_upload`), not this file.
    let intune_dir = package.release_intune();
    inside
        .remove_dir_all(&intune_dir)
        .map_err(io(&intune_dir))?;
    if settings.features.intune {
        inside
            .create_dir_all(&intune_dir)
            .map_err(io(&intune_dir))?;
        let out = intune_dir.join(format!("{package_name}.intunewin"));
        // Opened only when the content is packed, and checked then: the folder may have been
        // swapped for a link meanwhile.
        let p = adtwrap_intune::pack_with(&release, "Invoke-AppDeployToolkit.exe", &out, |out| {
            inside.create(out)
        })
        .map_err(|e| Error::Other(format!("Intune package: {e}")))?;
        log(&format!(
            "wrote Intune\\{} ({} KB)",
            out.file_name().unwrap_or_default().to_string_lossy(),
            p.size / 1024
        ));
    }

    // 7c2. The Workspace ONE package. What is uploaded is made anew from a checked copy
    // (`publish::ws1_upload`), not this file.
    let ws1_zip = format!("{package_name}.zip");
    if settings.features.workspaceone {
        // The folder was made and checked long before; it may be a link by now.
        let out = ws1_dir.join(&ws1_zip);
        let file = inside.create(&out).map_err(io(&out))?;
        let size = crate::publish::ws1_zip(&release, file, &out)?;
        log(&format!(
            "wrote WorkspaceONE\\{ws1_zip} ({} KB)",
            size / 1024
        ));
    }

    // 8. Documentation.
    let mut info = docs_info(
        settings,
        company,
        project,
        Some(&package),
        env,
        (&toolkit.version, &toolkit.source),
        &template_name,
        warnings.clone(),
    );
    info.installers = installers;
    info.changes = changes_since_previous(&package);
    info.approval = Some(crate::approval::report_line(company, &package));
    let docs_dir = package.documentation();
    inside.create_dir_all(&docs_dir).map_err(io(&docs_dir))?;
    // What the report needs, so a test run can refresh it without a new build.
    let report_info = package.release().join(REPORT_INFO);
    write_inside(
        inside,
        &report_info,
        &serde_json::to_string_pretty(&info).expect("report info serialises"),
    )?;
    write_inside(
        inside,
        &docs_dir.join("README-DEPLOY.md"),
        &docs::readme_deploy(project, &info)?,
    )?;
    write_inside(
        inside,
        &docs_dir.join("PACKAGING-REPORT.md"),
        &docs::packaging_report(project, &info)?,
    )?;
    let notes = docs_dir.join(NOTES);
    if !notes.exists() {
        write_inside(inside, &notes, docs::NOTES_TEMPLATE)?;
    }
    let changelog = docs_dir.join(CHANGELOG);
    let note = opts
        .change_note
        .clone()
        .unwrap_or_else(|| format!("Built with PSAppDeployToolkit {}.", toolkit.version));
    let entry = docs::changelog_entry(project, &env.date, &env.user, &[note]);
    let existing = std::fs::read_to_string(&changelog).ok();
    write_inside(
        inside,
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

/// Whether PowerShell's parser may go and look for a module this script names: `using module`
/// and `Import-DscResource` make it do so while it only parses, and a path on another server
/// would be signed in to. Says so rather too often than too seldom.
fn parser_looks_for_modules(text: &str) -> bool {
    // A backtick can stand inside a word, and before the line break a statement goes over.
    let text = text.replace('`', "").to_lowercase();
    if text.contains("dscresource") {
        return true;
    }
    text.match_indices("using").any(|(i, _)| {
        let mut rest = &text[i + "using".len()..];
        loop {
            let t = rest.trim_start();
            match t.strip_prefix("<#").and_then(|c| c.split_once("#>")) {
                Some((_, after)) => rest = after,
                None => break t.starts_with("module") || t.starts_with("assembly"),
            }
        }
    })
}

/// What Windows PowerShell's parser finds wrong in the script `text`, each with the step
/// whose lines it is on. Nothing when PowerShell cannot be started: the check is a help,
/// and the toolkit's own run still says it. The text is parsed from a file of the packager's
/// own, not from the share, where it could be another by now.
fn parse_problems(text: &str, fields: &[adtwrap_gen::FieldSpan], log: Log<'_>) -> Vec<String> {
    if parser_looks_for_modules(text) {
        log(
            "warning: a script names a module with `using module`, `using assembly` or Import-DscResource, so its syntax was not checked: PowerShell would look for the module already then",
        );
        return Vec::new();
    }
    let Ok(dir) = crate::publish::private_dir("adtwrap-parse-") else {
        return Vec::new();
    };
    let path = &dir.path().join("script.ps1");
    if std::fs::write(path, text).is_err() {
        return Vec::new();
    }
    const CHECK: &str = "$e = $null; [void][System.Management.Automation.Language.Parser]::ParseFile($env:ADTWRAP_PARSE, [ref]$null, [ref]$e); foreach ($x in $e) { '{0}|{1}' -f $x.Extent.StartLineNumber, $x.Message }";
    let mut cmd = adtwrap_process::powershell_command();
    cmd.env_remove("PSModulePath");
    cmd.env("ADTWRAP_PARSE", path);
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-EncodedCommand",
        &adtwrap_psadt::encode_command(CHECK),
    ]);
    let Ok(out) = cmd.output() else {
        return Vec::new();
    };
    adtwrap_process::text(&out.stdout)
        .lines()
        .filter_map(|l| {
            let (line, message) = l.split_once('|')?;
            let line: usize = line.trim().parse().ok()?;
            // The narrowest field that wrote the line: the step, not the whole phase.
            let step = fields
                .iter()
                .filter(|f| (f.start..=f.end).contains(&line) && !f.key.contains('.'))
                .min_by_key(|f| f.end - f.start)
                .map(|f| format!("{} ", f.key))
                .unwrap_or_default();
            Some(format!("{step}line {line}: {}", message.trim()))
        })
        .collect()
}

/// A file a build wrote, as the preview shows it: without the byte order mark and the
/// signature block a signed build appends. `None` when it is not there or not text.
pub fn built_text(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let text = text.strip_prefix(adtwrap_gen::ps::BOM).unwrap_or(&text);
    Some(crate::publish::without_signature(text).to_string())
}

/// Writes a file whole or not at all, so that nobody reading it sees half of it.
pub(crate) fn write_text(path: &Path, text: &str) -> Result<()> {
    adtwrap_core::write_atomic(path, text.as_bytes()).map_err(io(path))
}

/// [`write_text`] in a folder others can write to, through no link.
pub(crate) fn write_inside(inside: &Inside, path: &Path, text: &str) -> Result<()> {
    inside.write(path, text.as_bytes()).map_err(io(path))
}

/// The test runs recorded for a package. A file that is there but cannot be read is an
/// error: this is for adding to it, and written over, the runs in it would be gone.
pub(crate) fn read_tests_strict(package: &PackagePath) -> Result<Vec<docs::TestRun>> {
    let path = package.documentation().join("test-runs.json");
    match std::fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(&text).map_err(|e| {
            Error::Other(format!(
                "{} cannot be read ({e}); the runs in it are left as they are",
                path.display()
            ))
        }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(io(&path)(e)),
    }
}

/// Copies the folder `from`, which lies in `source`, to `to` in `inside`.
fn copy_tree(source: &Inside, from: &Path, inside: &Inside, to: &Path) -> Result<()> {
    source.check(from).map_err(io(from))?;
    copy_filtered(
        from,
        inside,
        to,
        |_| false,
        |rel, dest| {
            let src = from.join(rel);
            inside
                .copy_from(source, &src, dest)
                .map(drop)
                .map_err(io(&src))
        },
    )
}

/// Copies the verified toolkit into `Release\PSADT`, leaving out what no client uses: the
/// ADMX template (for Group Policy admins), the `New-ADTTemplate` frontends, debug symbols
/// and the PowerShellGet bookkeeping. `COPYING.Lesser`, the certificate and the culture
/// folders under `lib` stay.
///
/// The cache may be shared, so each file is read once, checked against the hashes recorded
/// when the toolkit was verified, and those bytes are written: a file changed, added or
/// removed there after `acquire` checked the folder stops the build.
fn copy_toolkit(toolkit: &Toolkit, inside: &Inside, to: &Path) -> Result<()> {
    let mut copied = std::collections::BTreeSet::new();
    copy_filtered(&toolkit.dir, inside, to, is_client_unused, |rel, dest| {
        use std::io::Write as _;
        let bytes = toolkit.read_verified(rel)?;
        inside
            .create(dest)
            .and_then(|mut f| f.write_all(&bytes))
            .map_err(io(dest))?;
        copied.insert(rel.to_path_buf());
        Ok(())
    })?;
    let gone: Vec<&str> = toolkit
        .files
        .keys()
        .map(String::as_str)
        .filter(|k| {
            let rel = Path::new(k);
            !copied.contains(rel) && !is_client_unused(rel) && !is_bookkeeping(rel)
        })
        .collect();
    if !gone.is_empty() {
        return Err(adtwrap_psadt::Error::Verify(format!(
            "files of PSAppDeployToolkit {} went missing from {} after it was verified ({}); remove that folder so the toolkit is fetched and verified again",
            toolkit.version,
            toolkit.dir.display(),
            gone.join(", ")
        ))
        .into());
    }
    Ok(())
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

/// Copies `from` to `to` in `inside`, leaving out what `skip` names and bookkeeping; `copy`
/// writes each file, given its path relative to `from` and its destination.
fn copy_filtered(
    from: &Path,
    inside: &Inside,
    to: &Path,
    skip: impl Fn(&Path) -> bool,
    mut copy: impl FnMut(&Path, &Path) -> Result<()>,
) -> Result<()> {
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
        refuse_link(&entry)?;
        if entry.file_type().is_dir() {
            inside.create_dir_all(&dest).map_err(io(&dest))?;
        } else if !is_bookkeeping(rel) {
            copy(rel, &dest)?;
        }
    }
    Ok(())
}

/// A link (symbolic link or junction) in a folder a release is made from. Copying would
/// follow it and ship whatever it points at, wherever that is, to every client.
fn refuse_link(entry: &walkdir::DirEntry) -> Result<()> {
    if entry.path_is_symlink() {
        return Err(Error::Other(format!(
            "{} is a link; a release takes only files and folders that are really there. Replace it with the file itself.",
            entry.path().display()
        )));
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

/// Copies the company's `.adtwrap\extensions` into the toolkit's extension folder in
/// `release`. Only files that are really there are taken, as from a template.
fn overlay_company_extensions(dir: &Path, inside: &Inside, release: &Path) -> Result<()> {
    copy_tree(
        &Inside::new(dir),
        dir,
        inside,
        &release.join(adtwrap_workspace::extensions::DIR),
    )
}

/// Copies a company template over the toolkit in `release`. Files of the verified toolkit
/// are never taken from the template: a template may carry them (a copy of a whole
/// `New-ADTTemplate` folder does), but only byte for byte as verified, else the build stops.
fn overlay_template(
    name: &str,
    dir: &Path,
    toolkit: &Toolkit,
    inside: &Inside,
    release: &Path,
) -> Result<()> {
    let source = Inside::new(dir);
    // The template's own branding images are written by `config_values`, not laid over.
    let files: Vec<walkdir::DirEntry> = walkdir::WalkDir::new(dir)
        .into_iter()
        .filter_entry(|e| !(e.depth() == 1 && e.file_name() == adtwrap_types::BRANDING_DIR))
        .collect::<std::result::Result<_, _>>()
        .map_err(|e| Error::Other(e.to_string()))?;
    let mut replaced = Vec::new();
    for entry in &files {
        refuse_link(entry)?;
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
        if entry.file_type().is_dir() {
            inside.create_dir_all(&dest).map_err(io(&dest))?;
        } else if !is_verified_toolkit_file(rel) && !is_bookkeeping(rel) {
            inside
                .copy_from(&source, entry.path(), &dest)
                .map_err(io(entry.path()))?;
        }
    }
    Ok(())
}

/// What the documents say about a build of `project`. `psadt` is the toolkit's version
/// and where it came from; `package` gives the recorded test runs.
#[allow(clippy::too_many_arguments)]
pub(crate) fn docs_info(
    settings: &Settings,
    company: &Company,
    project: &Project,
    package: Option<&PackagePath>,
    env: &Env,
    psadt: (&str, &str),
    template: &str,
    warnings: Vec<String>,
) -> DocsInfo {
    let features: Features = settings.features;
    let package_name = adtwrap_gen::package_name(&settings.package_pattern, &project.app);
    DocsInfo {
        package_name: package_name.clone(),
        date: env.date.clone(),
        packager: env.user.clone(),
        machine: env.machine.clone(),
        generator: env.generator.clone(),
        psadt_version: psadt.0.to_string(),
        psadt_source: psadt.1.to_string(),
        template: template.to_string(),
        intune: features.intune,
        sccm: features.sccm,
        workspaceone: features.workspaceone,
        content_share: company.config.sccm.content_share.clone(),
        intunewin: format!("{package_name}.intunewin"),
        workspaceone_zip: format!("{package_name}.zip"),
        workspaceone_detect: ws1_detect_script_name(project),
        detect_script: detect_script_name(project),
        log_path: config_value(company, project, "Toolkit", "LogPath")
            .unwrap_or_else(|| r"C:\Windows\Logs\Software".into()),
        warnings,
        tests: package.map(read_tests).unwrap_or_default(),
        installers: Vec::new(),
        approval: None,
        // Read and compared when the report is written, not for every preview.
        changes: None,
    }
}

/// How the project file differs from the one of the version before this one, if any.
pub(crate) fn changes_since_previous(package: &PackagePath) -> Option<docs::VersionChanges> {
    let mut all = package.siblings();
    all.push(package.version.clone());
    adtwrap_workspace::package::sort_versions_desc(&mut all);
    let at = all.iter().position(|v| *v == package.version)?;
    let from = all.get(at + 1)?.clone();
    let previous = PackagePath {
        version: from.clone(),
        ..package.clone()
    };
    // Both as adtwrap writes them, so a file written by hand or by an earlier adtwrap
    // shows what differs, not how it is spelled.
    let read = |p: &PackagePath| {
        ProjectDir::open(&p.project())
            .ok()
            .map(|pd| adtwrap_core::to_toml(&pd.project))
    };
    let (old, new) = (read(&previous)?, read(package)?);
    Some(docs::VersionChanges {
        from,
        lines: docs::line_diff(&old, &new),
    })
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

/// Every file under `root` with its size and SHA-256. `known` gives the hash of a file
/// (by its path in lower case) already read, used when the size is the same.
fn list_files(
    root: &Path,
    known: &std::collections::HashMap<String, (u64, String)>,
) -> Result<Vec<ManifestFile>> {
    let mut out = Vec::new();
    for e in walkdir::WalkDir::new(root)
        .into_iter()
        .filter_map(std::result::Result::ok)
        .filter(|e| e.file_type().is_file())
    {
        let path = e
            .path()
            .strip_prefix(root)
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        let size = e.metadata().map_or(0, |m| m.len());
        let sha256 = match known.get(&path.to_ascii_lowercase()) {
            Some((s, hash)) if *s == size => hash.clone(),
            _ => adtwrap_inspect::sha256_file(e.path()).map_err(io(e.path()))?,
        };
        out.push(ManifestFile {
            path,
            size,
            sha256: Some(sha256),
        });
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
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

/// One value a build writes into `config.psd1`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ConfigValue {
    pub section: String,
    pub key: String,
    /// As written after `=`; may hold line breaks.
    pub literal: String,
    /// Where the value comes from, for the warning when the key is missing.
    pub origin: &'static str,
    /// The project field it comes from (`config.Toolkit.LogPath`, `app.icon`); `None`
    /// for company settings.
    pub field: Option<String>,
    /// A branding image to copy into `Release\PSADT\Assets` under this name.
    pub asset: Option<(PathBuf, String)>,
}

/// What a build writes into `config.psd1`: company defaults, branding and the project's
/// `[config]`, in the order it writes them (a later value of the same key wins). Nothing
/// is copied or written; the files are only looked at.
pub(crate) fn config_values(
    company: &Company,
    project: &Project,
    project_root: &Path,
    diags: &mut Vec<Diagnostic>,
) -> Vec<ConfigValue> {
    let mut values: Vec<ConfigValue> = Vec::new();
    let mut push = |section: &str,
                    key: &str,
                    literal: String,
                    origin: &'static str,
                    field: Option<String>,
                    asset: Option<(PathBuf, String)>| {
        values.push(ConfigValue {
            section: section.into(),
            key: key.into(),
            literal,
            origin,
            field,
            asset,
        });
    };

    // Branding: the package's template's, else what `company.toml` still has from before
    // templates carried it.
    let template = company
        .template_name(project.template.as_deref())
        .and_then(|n| company.template(&n).ok());
    let tb = template.as_ref().map(|t| &t.settings.branding);
    let b = &company.config.branding;
    let pick = |t: Option<&String>, c: Option<&String>| -> Option<(String, &'static str)> {
        t.map(|v| (v.clone(), "template"))
            .or_else(|| c.map(|v| (v.clone(), "company")))
    };

    if let Some((name, origin)) = pick(
        tb.and_then(|b| b.company_name.as_ref()),
        company.config.company_name.as_ref(),
    ) {
        push(
            "Toolkit",
            "CompanyName",
            psd1::literal(&ParamValue::from(name.as_str())),
            origin,
            None,
            None,
        );
    }
    if let Some((accent, origin)) = pick(
        tb.and_then(|b| b.accent_color.as_ref()),
        b.accent_color.as_ref(),
    ) {
        let hex = accent.trim_start_matches('#');
        if hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
            push(
                "UI",
                "FluentAccentColor",
                format!("0xFF{}", hex.to_ascii_uppercase()),
                origin,
                None,
                None,
            );
        } else {
            diags.push(Diagnostic::warning(
                format!("{origin}.branding.accent_color"),
                format!("`{accent}` is not a colour like #0B5CAD"),
            ));
        }
    }

    // Branding images: the template's or company's, else the application's own icon for
    // the logo. A path outside its folder is never looked at.
    let mut image = |key: &str, src: Option<PathBuf>, origin: &'static str, from_app: bool| {
        let Some(src) = src.filter(|p| p.is_file()) else {
            return;
        };
        let name = src
            .file_name()
            .expect("a file")
            .to_string_lossy()
            .into_owned();
        push(
            "Assets",
            key,
            psd1::literal(&ParamValue::from(format!("..\\Assets\\{name}"))),
            origin,
            from_app.then(|| "app.icon".to_string()),
            Some((src, name)),
        );
    };
    let resolve = |picked: Option<(String, &'static str)>| -> (Option<PathBuf>, &'static str) {
        match picked {
            Some((rel, "template")) => (template.as_ref().and_then(|t| t.asset(&rel)), "template"),
            Some((rel, origin)) => (company.asset(&rel), origin),
            None => (None, "company"),
        }
    };
    let app_icon = project
        .app
        .icon
        .as_deref()
        .and_then(|i| adtwrap_core::join_inside(project_root, i));
    let icon_pick = pick(tb.and_then(|b| b.icon.as_ref()), b.icon.as_ref());
    let icon_set = icon_pick.is_some();
    let (logo, logo_origin) = resolve(icon_pick);
    let logo = logo.filter(|p| p.is_file());
    let from_app = logo.is_none();
    image(
        "Logo",
        logo.or_else(|| app_icon.clone()),
        if from_app {
            "application icon"
        } else {
            logo_origin
        },
        from_app,
    );
    let (dark, dark_origin) = resolve(pick(
        tb.and_then(|b| b.icon_dark.as_ref()),
        b.icon_dark.as_ref(),
    ));
    let dark = dark.filter(|p| p.is_file());
    let dark_from_app = dark.is_none() && !icon_set;
    image(
        "LogoDark",
        dark.or_else(|| {
            if dark_from_app {
                app_icon.clone()
            } else {
                None
            }
        }),
        dark_origin,
        dark_from_app,
    );
    let (banner, banner_origin) =
        resolve(pick(tb.and_then(|b| b.banner.as_ref()), b.banner.as_ref()));
    image("Banner", banner, banner_origin, false);

    for (origin, table) in [
        ("company", &company.config.config),
        ("project", &project.config),
    ] {
        for (section, keys) in table {
            for (key, value) in keys {
                push(
                    section,
                    key,
                    psd1::literal(value),
                    origin,
                    (origin == "project").then(|| format!("config.{section}.{key}")),
                    None,
                );
            }
        }
    }
    values
}

/// Writes `values` into the text of `config.psd1`. Returns how many were written, and
/// the lines the project's fields ended up on. A key the file does not have is warned
/// about.
pub(crate) fn apply_config(
    text: &mut String,
    values: &[ConfigValue],
    diags: &mut Vec<Diagnostic>,
) -> (usize, Vec<FieldSpan>) {
    let mut n = 0;
    // The last value written to a key, and the fields that wrote it.
    let mut written: Vec<(&str, &str, &str, Vec<&str>)> = Vec::new();
    for v in values {
        if psd1::set(text, &v.section, &v.key, &v.literal) {
            n += 1;
            let field = v.field.as_deref();
            match written
                .iter_mut()
                .find(|(s, k, _, _)| *s == v.section && *k == v.key)
            {
                // The later value wins, and so do the fields it comes from.
                Some(w) => {
                    w.2 = &v.literal;
                    w.3 = field.into_iter().collect();
                }
                None => written.push((&v.section, &v.key, &v.literal, field.into_iter().collect())),
            }
        } else {
            diags.push(Diagnostic::warning(
                format!("config.{}.{}", v.section, v.key),
                format!(
                    "config.psd1 has no {}.{}; the {} value was not written",
                    v.section, v.key, v.origin
                ),
            ));
        }
    }
    // Where the values are now: a value over several lines moves the ones below it.
    let mut spans = Vec::new();
    for (section, key, literal, fields) in written {
        let Some(at) = psd1::find(text, section, key) else {
            continue;
        };
        let start = at + 1;
        let end = start + literal.matches('\n').count();
        for field in fields {
            spans.push(FieldSpan {
                key: field.to_string(),
                start,
                end,
            });
        }
    }
    (n, spans)
}

/// Writes company defaults, branding and the project's `[config]` into `config.psd1`,
/// and copies the branding images next to it.
fn patch_config(
    company: &Company,
    project: &Project,
    project_root: &Path,
    inside: &Inside,
    release: &Path,
    diags: &mut Vec<Diagnostic>,
) -> Result<usize> {
    let path = release.join("Config").join("config.psd1");
    let mut text = std::fs::read_to_string(&path).map_err(io(&path))?;
    let values = config_values(company, project, project_root, diags);
    let assets = release.join("Assets");
    for (src, name) in values.iter().filter_map(|v| v.asset.as_ref()) {
        inside.create_dir_all(&assets).map_err(io(&assets))?;
        copy_image(company, project_root, src, inside, &assets.join(name))?;
    }
    let (n, _) = apply_config(&mut text, &values, diags);
    write_inside(inside, &path, &text)?;
    Ok(n)
}

/// Copies a branding image into the release: the application's own icon from the project, the
/// others from the company's folder. Only a picture that is really there: a link, or a file of
/// another kind, would put something else the packager can read into the release.
fn copy_image(
    company: &Company,
    project_root: &Path,
    src: &Path,
    inside: &Inside,
    to: &Path,
) -> Result<()> {
    use std::io::Read as _;
    let from = match src.strip_prefix(project_root) {
        Ok(_) => Inside::new(project_root),
        Err(_) => Inside::new(&company.meta_dir()),
    };
    let mut start = Vec::new();
    from.open(src)
        .and_then(|f| f.take(16).read_to_end(&mut start))
        .map_err(io(src))?;
    if !is_image(&start) {
        return Err(Error::Other(format!(
            "{} is not a picture (PNG, ICO, JPEG, BMP, GIF, TIFF or WebP)",
            src.display()
        )));
    }
    inside.copy_from(&from, src, to).map(drop).map_err(io(src))
}

/// Whether a file that starts with `b` is one of the kinds of picture the toolkit shows.
fn is_image(b: &[u8]) -> bool {
    [
        b"\x89PNG\r\n\x1a\n".as_slice(),
        b"\0\0\x01\0",
        b"\xff\xd8\xff",
        b"BM",
        b"GIF8",
        b"II*\0",
        b"MM\0*",
    ]
    .iter()
    .any(|start| b.starts_with(start))
        || (b.starts_with(b"RIFF") && b.get(8..12) == Some(b"WEBP".as_slice()))
}

/// The strings file with the welcome dialog's custom message as a build writes it, and the
/// line it is on. The template's line is named even when there is no message.
pub(crate) fn strings_text(text: &mut String, message: Option<&str>) -> Vec<FieldSpan> {
    let mut lines = 0;
    if let Some(message) = message.filter(|m| !m.is_empty()) {
        let literal = psd1::literal(&ParamValue::from(message));
        if psd1::set(text, "CloseAppsPrompt", "CustomMessage", &literal) {
            lines = literal.matches('\n').count();
        }
    }
    psd1::find(text, "CloseAppsPrompt", "CustomMessage")
        .map(|at| FieldSpan {
            key: "behaviour.custom_message".into(),
            start: at + 1,
            end: at + 1 + lines,
        })
        .into_iter()
        .collect()
}

/// The welcome dialog's custom message, in every strings file that has the key.
fn patch_strings(inside: &Inside, release: &Path, message: &str) -> Result<usize> {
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
            write_inside(inside, entry.path(), &text)?;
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
        copy_tree(&Inside::new(&kit), &kit, &Inside::new(tmp.path()), &release).unwrap();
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
            files: Default::default(),
        };
        (tmp, toolkit, release, template)
    }

    /// A script that does not parse is said with the step its broken line belongs to.
    #[test]
    fn a_script_that_does_not_parse_names_the_step() {
        if !cfg!(windows) {
            return;
        }
        let text = "function Install-ADTDeployment\n{\n    Write-ADTLogEntry 'a'\n    if ($x -eq ) { }\n}\n";
        let script = adtwrap_gen::script::Script {
            text: text.into(),
            spans: Vec::new(),
            fields: vec![
                adtwrap_gen::FieldSpan {
                    key: "install[0]".into(),
                    start: 3,
                    end: 3,
                },
                adtwrap_gen::FieldSpan {
                    key: "install[1]".into(),
                    start: 4,
                    end: 4,
                },
                adtwrap_gen::FieldSpan {
                    key: "install[1].script".into(),
                    start: 4,
                    end: 4,
                },
            ],
        };
        let problems = parse_problems(text, &script.fields, &mut |_| {});
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(
            problems[0].starts_with("install[1] line 4: "),
            "{problems:?}"
        );
        let fine = "Write-ADTLogEntry 'fine'\n";
        assert!(parse_problems(fine, &script.fields, &mut |_| {}).is_empty());
    }

    /// `Release\WorkspaceONE` is swapped for a junction once the detection script is in it:
    /// the zip is not written through it.
    #[cfg(windows)]
    #[test]
    fn a_folder_swapped_during_the_build_gets_no_zip() {
        use adtwrap_workspace::settings::PsadtSource;
        if adtwrap_psadt::local_module_versions()
            .iter()
            .all(|v| v != "4.1.8")
        {
            eprintln!("PSAppDeployToolkit 4.1.8 is not installed; the test is skipped");
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let mut company = Company::init("Contoso", &tmp.path().join("Contoso")).unwrap();
        company.config.psadt_version = Some("4.1.8".into());
        company.config.features.intune = Some(true);
        company.config.features.sccm = Some(false);
        company.config.features.workspaceone = Some(true);
        company.save().unwrap();
        let mut settings = Settings::default();
        settings.paths.psadt_cache = Some(tmp.path().join("cache"));
        settings.psadt.source = PsadtSource::LocalModule;
        let env = Env::fixed("tester", "2026-11-19");
        let made = crate::new_package(
            &company,
            &crate::NewRequest {
                installer: Some(
                    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/7z2409-x64.msi"),
                ),
                ..Default::default()
            },
            &env,
        )
        .unwrap();
        let package = PackagePath::from_project_dir(&company.root, &made.project_dir).unwrap();
        let run = |log: Log<'_>| {
            build(
                &settings,
                &company,
                &made.project_dir,
                &BuildOptions::default(),
                &env,
                log,
            )
        };
        let has = |dir: &Path, ext: &str| {
            std::fs::read_dir(dir)
                .unwrap()
                .any(|e| e.unwrap().path().extension().is_some_and(|x| x == ext))
        };
        run(&mut |_| {}).unwrap();
        assert!(has(&package.release_workspaceone(), "zip"));
        assert!(has(&package.release_intune(), "intunewin"));

        let elsewhere = tmp.path().join("elsewhere");
        std::fs::create_dir(&elsewhere).unwrap();
        let ws1 = package.release_workspaceone();
        let mut swapped = false;
        let e = run(&mut |line| {
            if line.ends_with("and the manifest") {
                std::fs::rename(&ws1, tmp.path().join("moved")).unwrap();
                let made = std::process::Command::new("cmd.exe")
                    .args(["/c", "mklink", "/J"])
                    .arg(&ws1)
                    .arg(&elsewhere)
                    .output()
                    .unwrap();
                swapped = made.status.success();
            }
        })
        .err()
        .unwrap();
        assert!(swapped);
        assert!(e.to_string().contains("is a link"), "{e}");
        assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0);
    }

    /// A junction in SupportFiles pointing outside the package is refused, not followed.
    #[test]
    fn links_are_not_copied_into_a_release() {
        if !cfg!(windows) {
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let outside = tmp.path().join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("secret.txt"), "x").unwrap();
        let support = tmp.path().join("SupportFiles");
        std::fs::create_dir_all(&support).unwrap();
        std::fs::write(support.join("ok.txt"), "x").unwrap();
        let made = std::process::Command::new("cmd.exe")
            .arg("/c")
            .arg("mklink")
            .arg("/J")
            .arg(support.join("linked"))
            .arg(&outside)
            .output()
            .unwrap();
        assert!(made.status.success());
        let inside = Inside::new(tmp.path());
        let e = copy_tree(&inside, &support, &inside, &tmp.path().join("Release")).unwrap_err();
        assert!(e.to_string().contains("is a link"), "{e}");
        assert!(!tmp.path().join(r"Release\linked\secret.txt").exists());
    }

    /// The company's extension module goes into every release, and a template's own is laid
    /// over it after.
    #[test]
    fn the_company_extensions_go_in_and_a_template_wins_over_them() {
        let (tmp, toolkit, release, template) = setup();
        let ext = |rel: &str| release.join(adtwrap_workspace::extensions::DIR).join(rel);
        write(
            &ext("PSAppDeployToolkit.Extensions.psm1"),
            "toolkit example",
        );
        write(
            &ext("PSAppDeployToolkit.Extensions.psd1"),
            "toolkit manifest",
        );
        let company = tmp.path().join("company-extensions");
        write(
            &company.join("PSAppDeployToolkit.Extensions.psm1"),
            "company",
        );
        write(&company.join(r"Private\Helpers.ps1"), "helpers");

        let inside = Inside::new(tmp.path());
        overlay_company_extensions(&company, &inside, &release).unwrap();
        let read = |rel: &str| std::fs::read_to_string(ext(rel)).unwrap();
        assert_eq!(read("PSAppDeployToolkit.Extensions.psm1"), "company");
        assert_eq!(read(r"Private\Helpers.ps1"), "helpers");
        // What the company does not carry stays the toolkit's.
        assert_eq!(
            read("PSAppDeployToolkit.Extensions.psd1"),
            "toolkit manifest"
        );

        write(
            &template.join(r"PSAppDeployToolkit.Extensions\PSAppDeployToolkit.Extensions.psm1"),
            "template",
        );
        overlay_template(
            "contoso",
            &template,
            &toolkit,
            &Inside::new(&release),
            &release,
        )
        .unwrap();
        assert_eq!(read("PSAppDeployToolkit.Extensions.psm1"), "template");
        assert_eq!(read(r"Private\Helpers.ps1"), "helpers");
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
        overlay_template(
            "contoso",
            &template,
            &toolkit,
            &Inside::new(&release),
            &release,
        )
        .unwrap();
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
        copy_toolkit(&verified(&kit), &Inside::new(tmp.path()), &release).unwrap();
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

    /// `kit` as `acquire` hands it over: with the record of every file's SHA-256.
    fn verified(kit: &Path) -> Toolkit {
        let files = walkdir::WalkDir::new(kit)
            .into_iter()
            .map(std::result::Result::unwrap)
            .filter(|e| e.file_type().is_file())
            .map(|e| {
                let rel = e.path().strip_prefix(kit).unwrap();
                (
                    rel.to_string_lossy().replace('\\', "/"),
                    adtwrap_inspect::sha256_file(e.path()).unwrap(),
                )
            })
            .collect();
        Toolkit {
            version: "4.1.8".into(),
            dir: kit.to_path_buf(),
            source: "local module".into(),
            signer: None,
            sha256: None,
            acquired: "2026-10-18".into(),
            files,
        }
    }

    /// A toolkit file changed, added or removed in the cache after it was checked never
    /// reaches the release.
    #[test]
    fn toolkit_files_changed_after_the_check_are_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let kit = tmp.path().join("toolkit");
        let module = r"PSAppDeployToolkit\PSAppDeployToolkit.psm1";
        write(&kit.join("Invoke-AppDeployToolkit.ps1"), "skeleton");
        write(&kit.join(module), "module");
        write(&kit.join(r"Config\config.psd1"), "config");
        write(
            &kit.join(r"PSAppDeployToolkit\ADMX\PSAppDeployToolkit.admx"),
            "x",
        );
        let toolkit = verified(&kit);
        let copy = |n: &str| copy_toolkit(&toolkit, &Inside::new(tmp.path()), &tmp.path().join(n));

        // Left out: the ADMX template can go without anything missing.
        std::fs::remove_dir_all(kit.join(r"PSAppDeployToolkit\ADMX")).unwrap();
        copy("as-verified").unwrap();

        write(&kit.join(module), "swapped");
        let e = copy("changed").unwrap_err().to_string();
        assert!(e.contains("changed after"), "{e}");
        assert!(!tmp.path().join("changed").join(module).exists());
        write(&kit.join(module), "module");

        write(&kit.join(r"PSAppDeployToolkit\Extra.ps1"), "added");
        let e = copy("added").unwrap_err().to_string();
        assert!(e.contains("is not one of the files"), "{e}");
        std::fs::remove_file(kit.join(r"PSAppDeployToolkit\Extra.ps1")).unwrap();

        std::fs::remove_file(kit.join(r"Config\config.psd1")).unwrap();
        let e = copy("removed").unwrap_err().to_string();
        assert!(e.contains("Config/config.psd1"), "{e}");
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
            let err = overlay_template(
                "contoso",
                &template,
                &toolkit,
                &Inside::new(&release),
                &release,
            )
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

    const CONFIG: &str = "@{\r\n    Assets = @{\r\n        Logo = '..\\Assets\\AppIcon.png'\r\n        LogoDark = '..\\Assets\\AppIcon.png'\r\n        Banner = '..\\Assets\\Banner.Classic.png'\r\n    }\r\n    Toolkit = @{\r\n        CompanyName = 'PSAppDeployToolkit'\r\n        LogPath = '$envWinDir\\Logs\\Software'\r\n    }\r\n    UI = @{\r\n        FluentAccentColor = $null\r\n        DialogStyle = 'Fluent'\r\n    }\r\n}\r\n";

    /// A company with a name, an accent and a banner, and a project with its own icon and
    /// `[config]`, one value over two lines.
    fn branded() -> (tempfile::TempDir, Company, Project, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("company");
        write(&root.join(r".adtwrap\branding\banner.png"), "GIF8 banner");
        let mut company = Company {
            name: "Contoso".into(),
            root,
            config: Default::default(),
        };
        company.config.company_name = Some("Contoso IT".into());
        company.config.branding.accent_color = Some("#0b5cad".into());
        company.config.branding.banner = Some(r"branding\banner.png".into());
        company
            .config
            .config
            .entry("UI".into())
            .or_default()
            .insert("DialogStyle".into(), "Classic".into());
        let project_root = tmp.path().join("project");
        write(&project_root.join(r"Assets\AppIcon.png"), "GIF8 icon");
        let mut project = Project::new(adtwrap_types::App::new("V", "N", "1"));
        project.app.icon = Some("Assets/AppIcon.png".into());
        let config = project.config.entry("Toolkit".into()).or_default();
        config.insert("LogPath".into(), "C:\\Logs\r\nSecond".into());
        config.insert("NoSuchKey".into(), true.into());
        project
            .config
            .entry("UI".into())
            .or_default()
            .insert("DialogStyle".into(), "Fluent".into());
        (tmp, company, project, project_root)
    }

    /// The icon goes into a package others install: a file that is no picture does not.
    #[test]
    fn an_icon_that_is_no_picture_is_refused() {
        let (tmp, company, project, project_root) = branded();
        let release = tmp.path().join("release");
        write(&release.join(r"Config\config.psd1"), CONFIG);
        write(&project_root.join(r"Assets\AppIcon.png"), "password=1");
        let err = patch_config(
            &company,
            &project,
            &project_root,
            &Inside::new(&release),
            &release,
            &mut Vec::new(),
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("is not a picture"), "{err}");
        assert!(!release.join(r"Assets\AppIcon.png").exists());
    }

    /// `using module` makes the parser look for the module it names.
    #[test]
    fn scripts_that_make_the_parser_look_for_modules_are_not_parsed() {
        for bad in [
            r"using module \\host\share\m.psm1",
            "USING\tModule x",
            "using <# a #> <# b #> module x",
            "using `\r\n module x",
            "us`ing assembly x.dll",
            "configuration c { Import-DscResource -ModuleName x }",
        ] {
            assert!(parser_looks_for_modules(bad), "{bad}");
        }
        for good in [
            "using namespace System.IO",
            "Write-Output 'done using the module'",
            "Get-Process",
        ] {
            assert!(!parser_looks_for_modules(good), "{good}");
        }
    }

    #[test]
    fn config_values_are_what_the_build_writes() {
        let (tmp, company, project, project_root) = branded();
        let release = tmp.path().join("release");
        write(&release.join(r"Config\config.psd1"), CONFIG);

        let mut seen = Vec::new();
        let values = config_values(&company, &project, &project_root, &mut seen);
        assert!(
            !release.join("Assets").exists(),
            "working out the values copies nothing"
        );
        let mut text = CONFIG.to_string();
        let (n, fields) = apply_config(&mut text, &values, &mut seen);

        let mut diags = Vec::new();
        let written = patch_config(
            &company,
            &project,
            &project_root,
            &Inside::new(&release),
            &release,
            &mut diags,
        )
        .unwrap();
        let built = std::fs::read_to_string(release.join(r"Config\config.psd1")).unwrap();
        assert_eq!(built, text);
        assert_eq!(written, n);
        assert_eq!(diags, seen);
        assert_eq!(
            std::fs::read_to_string(release.join(r"Assets\AppIcon.png")).unwrap(),
            "GIF8 icon"
        );
        assert_eq!(
            std::fs::read_to_string(release.join(r"Assets\banner.png")).unwrap(),
            "GIF8 banner"
        );
        assert_eq!(
            built,
            "@{\r\n    Assets = @{\r\n        Logo = '..\\Assets\\AppIcon.png'\r\n        LogoDark = '..\\Assets\\AppIcon.png'\r\n        Banner = '..\\Assets\\banner.png'\r\n    }\r\n    Toolkit = @{\r\n        CompanyName = 'Contoso IT'\r\n        LogPath = 'C:\\Logs\r\nSecond'\r\n    }\r\n    UI = @{\r\n        FluentAccentColor = 0xFF0B5CAD\r\n        DialogStyle = 'Fluent'\r\n    }\r\n}\r\n"
        );
        assert_eq!(n, 8);
        assert_eq!(
            diags
                .iter()
                .map(|d| d.location.as_str())
                .collect::<Vec<_>>(),
            ["config.Toolkit.NoSuchKey"]
        );

        // The project's fields name their lines; company values name none.
        let lines: Vec<&str> = built.lines().collect();
        let of = |key: &str| -> Vec<&str> {
            fields
                .iter()
                .filter(|f| f.key == key)
                .flat_map(|f| lines[f.start - 1..f.end].iter().copied())
                .collect()
        };
        assert_eq!(
            of("app.icon"),
            [
                "        Logo = '..\\Assets\\AppIcon.png'",
                "        LogoDark = '..\\Assets\\AppIcon.png'"
            ]
        );
        assert_eq!(
            of("config.Toolkit.LogPath"),
            ["        LogPath = 'C:\\Logs", "Second'"]
        );
        assert_eq!(
            of("config.UI.DialogStyle"),
            ["        DialogStyle = 'Fluent'"]
        );
        assert!(of("config.Toolkit.NoSuchKey").is_empty());
        assert_eq!(fields.len(), 4);
    }

    #[test]
    fn the_templates_branding_wins_over_the_companys() {
        let (_tmp, company, mut project, project_root) = branded();
        let mut t = adtwrap_types::TemplateSettings::default();
        t.branding.company_name = Some("Fabrikam".into());
        t.branding.accent_color = Some("#112233".into());
        t.branding.banner = Some(r"branding\wide.png".into());
        // Outside the template folder: never looked at.
        t.branding.icon = Some(r"..\..\logo.png".into());
        let made = company.create_template("fabrikam", None, &t).unwrap();
        write(&made.dir.join(r"branding\wide.png"), "wide");
        project.template = Some("fabrikam".into());

        let mut diags = Vec::new();
        let values = config_values(&company, &project, &project_root, &mut diags);
        let of = |key: &str| {
            values
                .iter()
                .rfind(|v| v.key == key)
                .map(|v| (v.literal.as_str(), v.origin))
        };
        assert_eq!(of("CompanyName"), Some(("'Fabrikam'", "template")));
        assert_eq!(of("FluentAccentColor"), Some(("0xFF112233", "template")));
        assert_eq!(of("Banner"), Some(("'..\\Assets\\wide.png'", "template")));
        // The logo falls back to the application's icon.
        assert_eq!(
            of("Logo"),
            Some(("'..\\Assets\\AppIcon.png'", "application icon"))
        );
        // The package's own [config] still has the last word.
        assert_eq!(of("LogPath").map(|v| v.1), Some("project"));
    }

    #[test]
    fn a_value_written_over_takes_the_line_from_the_field_before() {
        let (_tmp, mut company, project, project_root) = branded();
        // The company's [config] sets the logo after the application icon did.
        company
            .config
            .config
            .entry("Assets".into())
            .or_default()
            .insert("Logo".into(), "..\\Assets\\Company.png".into());
        let mut diags = Vec::new();
        let values = config_values(&company, &project, &project_root, &mut diags);
        let mut text = CONFIG.to_string();
        let (_, fields) = apply_config(&mut text, &values, &mut diags);
        assert!(text.contains("        Logo = '..\\Assets\\Company.png'\r\n"));
        let icon: Vec<usize> = fields
            .iter()
            .filter(|f| f.key == "app.icon")
            .map(|f| f.start)
            .collect();
        // LogoDark (line 4) still comes from the icon; Logo (line 3) no longer does.
        assert_eq!(icon, [4]);
    }

    #[test]
    fn the_strings_line_is_named_with_or_without_a_message() {
        let src = "@{\r\n    CloseAppsPrompt = @{\r\n        Fluent = @{\r\n            CustomMessage = 'inner'\r\n        }\r\n        CustomMessage = ''\r\n    }\r\n}\r\n";
        let span = |start, end| {
            vec![FieldSpan {
                key: "behaviour.custom_message".into(),
                start,
                end,
            }]
        };
        let mut t = src.to_string();
        assert_eq!(strings_text(&mut t, None), span(6, 6));
        assert_eq!(t, src);
        assert_eq!(strings_text(&mut t, Some("")), span(6, 6));
        assert_eq!(strings_text(&mut t, Some("Save\nfirst")), span(6, 7));
        assert!(t.contains("        CustomMessage = 'Save\nfirst'\r\n"));
    }
}
