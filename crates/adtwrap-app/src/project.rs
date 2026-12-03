//! What the window does to an open project: save an edited model back into
//! `adtwrap.toml` without losing the packager's comments, and render the script preview.

use std::path::{Path, PathBuf};

use adtwrap_core::ProjectDir;
use adtwrap_core::edit::Editor;
use adtwrap_gen::detect::Style;
use adtwrap_gen::script::Script;
use adtwrap_gen::{FieldSpan, ScriptOptions};
use adtwrap_types::{Diagnostic, Project};
use adtwrap_workspace::{Company, PackagePath, Settings};
use serde::Serialize;
use serde_json::Value;

use crate::{Env, Error, Result, io};

/// Top-level keys written as `[[array]]` tables.
const TABLE_ARRAYS: &[&str] = &[
    "install",
    "uninstall",
    "repair",
    "detection",
    "upgrade",
    "variants",
    "prerequisites",
];

/// Writes `project` into the project file at `project_dir`, touching only the keys whose
/// value changed, so comments and layout around everything else stay as they were.
pub fn save_project(project_dir: &Path, project: &Project) -> Result<Project> {
    let pd = ProjectDir::open(project_dir)?;
    let old = serde_json::to_value(&pd.project).expect("project serialises");
    let new = serde_json::to_value(project).expect("project serialises");
    if old == new {
        return Ok(pd.project);
    }
    let mut ed = Editor::open(&pd.file())?;
    let (Value::Object(old), Value::Object(new)) = (old, new) else {
        unreachable!("a project is a table");
    };
    for key in keys(&old, &new) {
        let (o, n) = (old.get(&key), new.get(&key));
        if o == n {
            continue;
        }
        if TABLE_ARRAYS.contains(&key.as_str()) {
            write_array(&mut ed, &key, o, n)?;
        } else {
            write_value(&mut ed, &mut vec![key.clone()], o, n)?;
        }
    }
    Ok(ed.save()?)
}

/// Writes what changed from `base` (the project as the window last read it) to `project`
/// into the project file, and keeps what changed in the file meanwhile: an import from the
/// command line, an edit by hand. Where both changed the same value, the window's wins.
/// Returns the project as the file holds it then.
pub fn save_project_since(
    project_dir: &Path,
    base: &Project,
    project: &Project,
) -> Result<Project> {
    let pd = ProjectDir::open(project_dir)?;
    if pd.project == *base {
        return save_project(project_dir, project);
    }
    let mut merged = serde_json::to_value(&pd.project).expect("project serialises");
    merge_changes(
        &mut merged,
        &serde_json::to_value(base).expect("project serialises"),
        &serde_json::to_value(project).expect("project serialises"),
    );
    let merged: Project = serde_json::from_value(merged).map_err(|e| {
        crate::Error::Other(format!(
            "the outside change and the window's do not fit together: {e}"
        ))
    })?;
    save_project(project_dir, &merged)
}

/// Puts into `disk` what differs from `base` to `ours`, table by table.
fn merge_changes(disk: &mut Value, base: &Value, ours: &Value) {
    match (disk, base, ours) {
        (Value::Object(d), Value::Object(b), Value::Object(o)) => {
            for key in keys(b, o) {
                match (b.get(&key), o.get(&key)) {
                    (x, y) if x == y => {}
                    (Some(x), Some(y)) => match d.get_mut(&key) {
                        Some(dv) => merge_changes(dv, x, y),
                        None => {
                            d.insert(key, y.clone());
                        }
                    },
                    (_, Some(y)) => {
                        d.insert(key, y.clone());
                    }
                    (Some(_), None) => {
                        d.remove(&key);
                    }
                    (None, None) => {}
                }
            }
        }
        (d, b, o) => {
            if b != o {
                *d = o.clone();
            }
        }
    }
}

fn keys(a: &serde_json::Map<String, Value>, b: &serde_json::Map<String, Value>) -> Vec<String> {
    let mut out: Vec<String> = a.keys().cloned().collect();
    out.extend(b.keys().filter(|k| !a.contains_key(*k)).cloned());
    out
}

fn write_value(
    ed: &mut Editor,
    path: &mut Vec<String>,
    old: Option<&Value>,
    new: Option<&Value>,
) -> Result<()> {
    match (old, new) {
        (_, None) => ed.set::<Value>(&keys_of(path), None)?,
        // Tables are walked so a change to one key leaves its neighbours alone; a table
        // that did not exist yet is created key by key rather than inline.
        (o, Some(Value::Object(n))) if matches!(o, None | Some(Value::Object(_))) => {
            let empty = serde_json::Map::new();
            let o = match o {
                Some(Value::Object(o)) => o,
                _ => &empty,
            };
            for k in keys(o, n) {
                if o.get(&k) == n.get(&k) {
                    continue;
                }
                path.push(k.clone());
                write_value(ed, path, o.get(&k), n.get(&k))?;
                path.pop();
            }
        }
        (_, Some(v)) => ed.set(&keys_of(path), Some(v))?,
    }
    Ok(())
}

fn write_array(ed: &mut Editor, key: &str, old: Option<&Value>, new: Option<&Value>) -> Result<()> {
    let empty = Vec::new();
    let as_list = |v: Option<&Value>| match v {
        Some(Value::Array(a)) => a.clone(),
        _ => empty.clone(),
    };
    let (old, new) = (as_list(old), as_list(new));
    // The entries the same at the start and at the end stay as they are, with the comments
    // above them; those between are replaced one for one, and the rest removed or put in
    // where they are in the list.
    let start = old.iter().zip(&new).take_while(|(o, n)| o == n).count();
    let end = old[start..]
        .iter()
        .rev()
        .zip(new[start..].iter().rev())
        .take_while(|(o, n)| o == n)
        .count();
    let (old, new) = (&old[start..old.len() - end], &new[start..new.len() - end]);
    for (i, (o, n)) in old.iter().zip(new).enumerate() {
        if o != n {
            ed.replace(key, start + i, n)?;
        }
    }
    let same = old.len().min(new.len());
    for _ in same..old.len() {
        ed.remove(key, start + same)?;
    }
    for (i, n) in new.iter().enumerate().skip(same) {
        ed.insert(key, start + i, n)?;
    }
    Ok(())
}

/// The script as a build would write it, the other files it writes from the project, and
/// the project's diagnostics.
#[derive(Debug, Clone, Serialize)]
pub struct Preview {
    pub script: Option<Script>,
    /// Why there is no script, when there is none.
    pub note: Option<String>,
    pub diagnostics: Vec<Diagnostic>,
    pub psadt_version: String,
    pub template: String,
    /// The detection scripts, the per-user stub, `config.psd1`, the strings file and `README-DEPLOY.md`, in
    /// that order. The data files need the toolkit and are left out without it.
    pub files: Vec<PreviewFile>,
}

/// Another file a build writes, as it would write it.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct PreviewFile {
    /// What the file is, whatever it is called: `detect`, `detect-ws1`, `per-user`,
    /// `config`, `strings` or `readme`.
    pub role: &'static str,
    /// The file name, e.g. `Detect-7-Zip.ps1`.
    pub name: String,
    pub text: String,
    /// The lines written from each project field, as in [`Script::fields`].
    pub fields: Vec<FieldSpan>,
}

/// Renders the script for an unsaved `project` belonging to `project_dir`. Nothing is
/// fetched and nothing is written: the skeleton comes from the company template or the
/// cached toolkit.
pub fn preview(
    settings: &Settings,
    company: Option<&Company>,
    project_dir: &Path,
    project: &Project,
    env: &Env,
) -> Result<Preview> {
    let settings = &company.map_or_else(|| settings.clone(), |c| crate::effective(settings, c));
    let version = settings.psadt.default_version.clone();
    let catalog = &match company {
        Some(c) => crate::catalog_for(settings, c, Some(project)),
        None => adtwrap_catalog::get_or_latest(&version).clone(),
    };
    let files = ProjectDir::open(project_dir)
        .map(|pd| pd.package_files())
        .unwrap_or_default();
    let mut diagnostics = crate::msi_checks::validate_all(project, catalog, project_dir, &files);
    let template = project
        .template
        .clone()
        .or_else(|| company.and_then(|c| c.config.default_template.clone()))
        .unwrap_or_else(|| "builtin".into());
    // Templates are the company's: without one there are none to look in.
    let template_dir = company.and_then(|c| c.template_dir(&template));
    let no_company;
    let company = match company {
        Some(c) => c,
        None => {
            no_company = Company {
                name: String::new(),
                root: project_dir.to_path_buf(),
                config: Default::default(),
            };
            &no_company
        }
    };
    let toolkit = adtwrap_psadt::cached(&crate::cache_dir(settings), &version);
    // A file of the release as the build starts it: the template's, else the toolkit's.
    let skeleton = |rel: &[&str]| {
        let rel: PathBuf = rel.iter().collect();
        template_dir
            .as_ref()
            .filter(|_| template != "builtin")
            .map(|d| d.join(&rel))
            .filter(|p| p.is_file())
            .or_else(|| toolkit.as_ref().map(|t| t.dir.join(&rel)))
            .filter(|p| p.is_file())
    };

    let mut out = Vec::new();
    let detect = |role, name, style| {
        let t = adtwrap_gen::detect::render_tagged(project, &env.generator, style);
        PreviewFile {
            role,
            name,
            // The byte order mark is for PowerShell, not the reader.
            text: t.text.trim_start_matches('\u{feff}').to_string(),
            fields: t.fields,
        }
    };
    out.push(detect(
        "detect",
        crate::build::detect_script_name(project),
        Style::Stdout,
    ));
    if settings.features.workspaceone {
        out.push(detect(
            "detect-ws1",
            crate::build::ws1_detect_script_name(project),
            Style::ExitCode,
        ));
    }
    if project.per_user.is_active() {
        let t = adtwrap_gen::per_user::render_tagged(project, &env.generator);
        out.push(PreviewFile {
            role: "per-user",
            name: adtwrap_gen::per_user::stub_name(project),
            text: t.text.trim_start_matches('\u{feff}').to_string(),
            fields: t.fields,
        });
    }
    // What the build would warn about while writing config.psd1 (a key the file does not
    // have, an accent that is no colour); nothing else reports these.
    let mut config_warnings = Vec::new();
    // A data file that cannot be read is left out; the build reports it.
    let read = |path: Option<PathBuf>| path.and_then(|p| std::fs::read_to_string(p).ok());
    // The byte order mark is for PowerShell, not the reader; it is no line of its own.
    let shown = |text: String| match text.strip_prefix(adtwrap_gen::ps::BOM) {
        Some(rest) => rest.to_string(),
        None => text,
    };
    if let Some(mut text) = read(skeleton(&["Config", "config.psd1"])) {
        let values =
            crate::build::config_values(company, project, project_dir, &mut config_warnings);
        let (_, fields) = crate::build::apply_config(&mut text, &values, &mut config_warnings);
        out.push(PreviewFile {
            role: "config",
            name: "config.psd1".into(),
            text: shown(text),
            fields,
        });
    }
    diagnostics.extend(config_warnings);
    if let Some(mut text) = read(skeleton(&["Strings", "strings.psd1"])) {
        let fields =
            crate::build::strings_text(&mut text, project.behaviour.custom_message.as_deref());
        out.push(PreviewFile {
            role: "strings",
            name: "strings.psd1".into(),
            text: shown(text),
            fields,
        });
    }
    let warnings: Vec<Diagnostic> = diagnostics
        .iter()
        .filter(|d| !d.is_error())
        .cloned()
        .collect();
    let info = crate::build::docs_info(
        settings,
        company,
        project,
        PackagePath::from_project_dir(&company.root, project_dir).as_ref(),
        env,
        (
            toolkit
                .as_ref()
                .map_or(version.as_str(), |t| t.version.as_str()),
            toolkit.as_ref().map_or("", |t| t.source.as_str()),
        ),
        &template,
        warnings.iter().map(ToString::to_string).collect(),
    );
    // A document that does not render is left out of the preview; the build reports it.
    if let Ok(text) = adtwrap_gen::docs::readme_deploy(project, &info) {
        out.push(PreviewFile {
            role: "readme",
            name: "README-DEPLOY.md".into(),
            text,
            fields: Vec::new(),
        });
    }

    let Some(skeleton) = skeleton(&["Invoke-AppDeployToolkit.ps1"]) else {
        return Ok(Preview {
            script: None,
            note: Some(format!(
                "PSAppDeployToolkit {version} is not in the cache yet. Build once, or fetch it under Settings → PSADT."
            )),
            diagnostics,
            psadt_version: version,
            template,
            files: out,
        });
    };
    let text = std::fs::read_to_string(&skeleton).map_err(io(&skeleton))?;
    let script = adtwrap_gen::script::render(
        &text,
        project,
        catalog,
        &ScriptOptions {
            date: &env.date,
            generator: &env.generator,
        },
    )
    .map_err(Error::Gen)?;
    Ok(Preview {
        script: Some(script),
        note: None,
        diagnostics,
        psadt_version: version,
        template,
        files: out,
    })
}

fn keys_of(p: &[String]) -> Vec<&str> {
    p.iter().map(String::as_str).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use adtwrap_types::{Action, App, Phase};

    /// The window saves what it changed since it read the file; what changed in the file
    /// meanwhile stays.
    #[test]
    fn a_save_keeps_what_changed_outside_the_window() {
        let tmp = tempfile::tempdir().unwrap();
        let base = Project::new(App::new("V", "N", "1.0"));
        ProjectDir::create(tmp.path(), base.clone()).unwrap();

        // Outside: the language and a step.
        let mut outside = base.clone();
        outside.app.lang = "DE".into();
        outside
            .install
            .push(Action::command(Phase::Main, "Start-ADTMsiProcess", "msi"));
        save_project(tmp.path(), &outside).unwrap();

        // The window, from the base: the description and the countdown.
        let mut ours = base.clone();
        ours.app.description = Some("Notes".into());
        ours.behaviour.close_countdown = 120;
        let saved = save_project_since(tmp.path(), &base, &ours).unwrap();
        assert_eq!(saved.app.lang, "DE");
        assert_eq!(saved.install.len(), 1);
        assert_eq!(saved.app.description.as_deref(), Some("Notes"));
        assert_eq!(saved.behaviour.close_countdown, 120);
        assert_eq!(ProjectDir::open(tmp.path()).unwrap().project, saved);

        // Both changed the same value: the window's wins.
        let base = saved.clone();
        let mut outside = saved.clone();
        outside.app.lang = "FR".into();
        save_project(tmp.path(), &outside).unwrap();
        let mut ours = base.clone();
        ours.app.lang = "SV".into();
        assert_eq!(
            save_project_since(tmp.path(), &base, &ours)
                .unwrap()
                .app
                .lang,
            "SV"
        );
    }

    #[test]
    fn save_keeps_comments_and_writes_only_changes() {
        let tmp = tempfile::tempdir().unwrap();
        let mut project = Project::new(App::new("V", "N", "1.0"));
        project.install.push(
            Action::command(Phase::Main, "Start-ADTMsiProcess", "msi").with("Action", "Install"),
        );
        let pd = ProjectDir::create(tmp.path(), project.clone()).unwrap();
        let file = pd.file();
        let text = std::fs::read_to_string(&file).unwrap();
        let text = text.replace("[app]", "# who makes it\n[app]");
        std::fs::write(&file, text).unwrap();

        project.app.version = "2.0".into();
        project.behaviour.close_countdown = 120;
        project.install[0].description = Some("the MSI".into());
        project
            .config
            .entry("Toolkit".into())
            .or_default()
            .insert("CompanyName".into(), "Contoso".into());
        let saved = save_project(tmp.path(), &project).unwrap();
        assert_eq!(saved, project);
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("# who makes it\n[app]"), "{text}");
        assert!(
            !text.contains("CompanyName = {"),
            "tables are not inline: {text}"
        );

        project
            .install
            .push(Action::command(Phase::Post, "Remove-ADTFile", "tidy"));
        assert_eq!(save_project(tmp.path(), &project).unwrap(), project);
        project.install.clear();
        assert_eq!(save_project(tmp.path(), &project).unwrap(), project);
        project
            .upgrade
            .push(adtwrap_types::UpgradeRule::ProductCode {
                product_code: "{23170F69-40C1-2702-2301-000001000000}".into(),
                description: None,
            });
        assert_eq!(save_project(tmp.path(), &project).unwrap(), project);
    }

    #[test]
    fn a_step_added_or_removed_leaves_the_others_where_they_are() {
        let tmp = tempfile::tempdir().unwrap();
        let mut project = Project::new(App::new("V", "N", "1.0"));
        project
            .install
            .push(Action::command(Phase::Main, "Start-ADTMsiProcess", "msi"));
        project
            .install
            .push(Action::command(Phase::Post, "Remove-ADTFile", "tidy"));
        project.uninstall.push(Action::command(
            Phase::Main,
            "Uninstall-ADTApplication",
            "un",
        ));
        let pd = ProjectDir::create(tmp.path(), project.clone()).unwrap();
        let file = pd.file();
        let text = std::fs::read_to_string(&file).unwrap();
        let text = text.replacen("[[install]]", "# The MSI.\n[[install]]", 1);
        std::fs::write(&file, text).unwrap();
        let at = |text: &str, s: &str| text.find(s).unwrap_or_else(|| panic!("{s} in {text}"));

        // "+": the new step goes after the last install step, before the uninstall ones.
        project
            .install
            .push(Action::command(Phase::Post, "Copy-ADTFile", "copy"));
        assert_eq!(save_project(tmp.path(), &project).unwrap(), project);
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(at(&text, "# The MSI.") < at(&text, "\"tidy\""), "{text}");
        assert!(at(&text, "\"tidy\"") < at(&text, "\"copy\""), "{text}");
        assert!(at(&text, "\"copy\"") < at(&text, "[[uninstall]]"), "{text}");
        assert!(at(&text, "[app]") < at(&text, "# The MSI."), "{text}");

        // A step removed from the middle takes nothing else along.
        project.install.remove(1);
        assert_eq!(save_project(tmp.path(), &project).unwrap(), project);
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("# The MSI.\n[[install]]"), "{text}");
        assert!(!text.contains("tidy"), "{text}");
        assert!(at(&text, "\"copy\"") < at(&text, "[[uninstall]]"), "{text}");
    }

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    /// A cached toolkit 4.1.8 in `cache`, with small data files.
    fn cache_toolkit(cache: &Path) {
        let kit = cache.join("psadt").join("4.1.8");
        write(
            &kit.join("Invoke-AppDeployToolkit.ps1"),
            include_str!(
                "../../adtwrap-gen/tests/fixtures/psadt-4.1.8-Invoke-AppDeployToolkit.ps1"
            ),
        );
        write(
            &kit.join("PSAppDeployToolkit")
                .join("PSAppDeployToolkit.psd1"),
            "@{}",
        );
        write(
            &kit.join("Config").join("config.psd1"),
            "@{\r\n    Toolkit = @{\r\n        CompanyName = 'PSAppDeployToolkit'\r\n        LogPath = '$envWinDir\\Logs\\Software'\r\n    }\r\n}\r\n",
        );
        write(
            &kit.join("Strings").join("strings.psd1"),
            "@{\r\n    CloseAppsPrompt = @{\r\n        CustomMessage = ''\r\n    }\r\n}\r\n",
        );
        write(
            &kit.join(".adtwrap-toolkit.json"),
            r#"{"version":"4.1.8","source":"local module","signer":null,"sha256":null,"acquired":"2026-01-01"}"#,
        );
    }

    fn roles(p: &Preview) -> Vec<&str> {
        p.files.iter().map(|f| f.role).collect()
    }

    #[test]
    fn preview_shows_the_other_files_a_build_writes() {
        let tmp = tempfile::tempdir().unwrap();
        let cache = tmp.path().join("cache");
        let mut settings = Settings::default();
        settings.paths.psadt_cache = Some(cache.clone());
        let company = Company {
            name: "Contoso".into(),
            root: tmp.path().join("company"),
            config: Default::default(),
        };
        let mut project = Project::new(App::new("Igor Pavlov", "7-Zip", "24.09"));
        project.detection.push(adtwrap_types::DetectionRule::Msi {
            product_code: "{23170F69-40C1-2702-2409-000001000000}".into(),
            version: None,
            op: Default::default(),
        });
        project
            .config
            .entry("Toolkit".into())
            .or_default()
            .insert("LogPath".into(), "C:\\Logs".into());
        project.behaviour.custom_message = Some("Save your work".into());
        let dir = tmp.path().join("project");
        let env = Env::current();

        // Without the toolkit: no script, no data files; the detection script and the
        // document need none.
        let p = preview(&settings, Some(&company), &dir, &project, &env).unwrap();
        assert!(p.script.is_none());
        assert_eq!(roles(&p), ["detect", "readme"]);

        cache_toolkit(&cache);
        let p = preview(&settings, Some(&company), &dir, &project, &env).unwrap();
        assert!(p.script.is_some());
        assert_eq!(roles(&p), ["detect", "config", "strings", "readme"]);
        let detect = &p.files[0];
        assert_eq!(detect.name, "Detect-7-Zip.ps1");
        assert_eq!(
            format!("\u{feff}{}", detect.text),
            adtwrap_gen::detect::render(&project, &env.generator)
        );
        assert!(
            detect
                .fields
                .iter()
                .any(|f| f.key == "detection[0].product_code")
        );

        let line = |file: &PreviewFile, key: &str| -> Vec<String> {
            let lines: Vec<&str> = file.text.lines().collect();
            file.fields
                .iter()
                .filter(|f| f.key == key)
                .flat_map(|f| lines[f.start - 1..f.end].iter().map(|l| l.to_string()))
                .collect()
        };
        assert_eq!(
            line(&p.files[1], "config.Toolkit.LogPath"),
            ["        LogPath = 'C:\\Logs'"]
        );
        assert_eq!(
            line(&p.files[2], "behaviour.custom_message"),
            ["        CustomMessage = 'Save your work'"]
        );
        let readme = &p.files[3];
        assert_eq!(readme.name, "README-DEPLOY.md");
        assert!(readme.text.contains("7-Zip") && readme.text.contains("Detect-7-Zip.ps1"));
        assert!(readme.fields.is_empty());

        // A key config.psd1 does not have is warned about, as the build would.
        let mut odd = project.clone();
        odd.config
            .entry("Toolkit".into())
            .or_default()
            .insert("NoSuchKey".into(), true.into());
        let p = preview(&settings, Some(&company), &dir, &odd, &env).unwrap();
        let missing: Vec<&Diagnostic> = p
            .diagnostics
            .iter()
            .filter(|d| d.location == "config.Toolkit.NoSuchKey")
            .collect();
        assert_eq!(missing.len(), 1);

        // A byte order mark is not shown; the lines stay where they were.
        let kit = cache.join("psadt").join("4.1.8");
        let config = kit.join("Config").join("config.psd1");
        let plain = std::fs::read_to_string(&config).unwrap();
        let shown = preview(&settings, Some(&company), &dir, &project, &env)
            .unwrap()
            .files[1]
            .text
            .clone();
        std::fs::write(&config, format!("\u{feff}{plain}")).unwrap();
        let p = preview(&settings, Some(&company), &dir, &project, &env).unwrap();
        assert_eq!(p.files[1].text, shown);
        assert_eq!(
            line(&p.files[1], "config.Toolkit.LogPath"),
            ["        LogPath = 'C:\\Logs'"]
        );
        // A data file that cannot be read is left out; the rest of the preview stays.
        std::fs::write(kit.join("Strings").join("strings.psd1"), [0xff, 0xfe, 0x00]).unwrap();
        let p = preview(&settings, Some(&company), &dir, &project, &env).unwrap();
        assert!(p.script.is_some());
        assert_eq!(roles(&p), ["detect", "config", "readme"]);
        // The per-user stub comes after the detection scripts, with its fields.
        let mut per_user = project.clone();
        per_user
            .per_user
            .registry
            .push(adtwrap_types::PerUserValue {
                key: r"Software\7-Zip".into(),
                name: "Theme".into(),
                value: Some("Dark".into()),
                ..Default::default()
            });
        let p = preview(&settings, Some(&company), &dir, &per_user, &env).unwrap();
        assert_eq!(roles(&p), ["detect", "per-user", "config", "readme"]);
        assert_eq!(p.files[1].name, "PerUser-Igor_Pavlov_7-Zip.ps1");
        assert!(!p.files[1].text.starts_with('\u{feff}'));
        assert_eq!(
            line(&p.files[1], "per_user.registry[0].value"),
            [
                r"    Set-RegistryValue -Path 'HKCU:\Software\7-Zip' -Name 'Theme' -Type 'String' -Value 'Dark'"
            ]
        );
        // Without a company there are no templates to look in.
        let mut templated = project.clone();
        templated.template = Some("contoso".into());
        write(
            &dir.join(".adtwrap")
                .join("templates")
                .join("contoso")
                .join("Config")
                .join("config.psd1"),
            "@{}",
        );
        let p = preview(&settings, None, &dir, &templated, &env).unwrap();
        assert_eq!(p.files[1].text, shown);
        std::fs::write(&config, &plain).unwrap();
        std::fs::write(
            kit.join("Strings").join("strings.psd1"),
            "@{\r\n    CloseAppsPrompt = @{\r\n        CustomMessage = ''\r\n    }\r\n}\r\n",
        )
        .unwrap();

        settings.features.workspaceone = true;
        let p = preview(&settings, Some(&company), &dir, &project, &env).unwrap();
        assert_eq!(
            roles(&p),
            ["detect", "detect-ws1", "config", "strings", "readme"]
        );
        assert_eq!(p.files[1].name, "Detect-7-Zip-WS1.ps1");
        assert_eq!(
            format!("\u{feff}{}", p.files[1].text),
            adtwrap_gen::detect::render_with(
                &project,
                &env.generator,
                adtwrap_gen::detect::Style::ExitCode
            )
        );
        assert!(
            p.files[4].text.contains("Detect-7-Zip-WS1.ps1"),
            "the document names the Workspace ONE script"
        );
    }
}
