//! What the window does to an open project: save an edited model back into
//! `adtwrap.toml` without losing the packager's comments, and render the script preview.

use std::path::Path;

use adtwrap_core::ProjectDir;
use adtwrap_core::edit::Editor;
use adtwrap_gen::ScriptOptions;
use adtwrap_gen::script::Script;
use adtwrap_types::{Diagnostic, Project};
use adtwrap_workspace::{Company, Settings};
use serde::Serialize;
use serde_json::Value;

use crate::{Env, Error, Result, io};

/// Top-level keys written as `[[array]]` tables.
const TABLE_ARRAYS: &[&str] = &["install", "uninstall", "repair", "detection", "upgrade"];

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
    if old.len() == new.len() {
        // Same length: replace only the entries that changed, keeping comments above them.
        for (i, (o, n)) in old.iter().zip(&new).enumerate() {
            if o != n {
                ed.replace(key, i, n)?;
            }
        }
    } else {
        for _ in 0..old.len() {
            ed.remove(key, 0)?;
        }
        for n in &new {
            ed.push(key, n)?;
        }
    }
    Ok(())
}

/// The script as a build would write it, plus the project's diagnostics.
#[derive(Debug, Clone, Serialize)]
pub struct Preview {
    pub script: Option<Script>,
    /// Why there is no script, when there is none.
    pub note: Option<String>,
    pub diagnostics: Vec<Diagnostic>,
    pub psadt_version: String,
    pub template: String,
}

/// Renders the script for an unsaved `project` belonging to `project_dir`. Nothing is
/// fetched: the skeleton comes from the company template or the cached toolkit.
pub fn preview(
    settings: &Settings,
    company: Option<&Company>,
    project_dir: &Path,
    project: &Project,
    env: &Env,
) -> Result<Preview> {
    let version = settings.psadt.default_version.clone();
    let catalog = adtwrap_catalog::get_or_latest(&version);
    let files = ProjectDir::open(project_dir)
        .map(|pd| pd.package_files())
        .unwrap_or_default();
    let diagnostics = adtwrap_core::validate::validate(project, catalog, project_dir, &files);
    let template = project
        .template
        .clone()
        .or_else(|| company.and_then(|c| c.config.default_template.clone()))
        .unwrap_or_else(|| "builtin".into());

    let skeleton = if template == "builtin" {
        adtwrap_psadt::cached(&crate::cache_dir(settings), &version).map(|t| t.script_template())
    } else {
        company
            .and_then(|c| c.template_dir(&template))
            .map(|d| d.join("Invoke-AppDeployToolkit.ps1"))
            .filter(|p| p.is_file())
            .or_else(|| {
                adtwrap_psadt::cached(&crate::cache_dir(settings), &version)
                    .map(|t| t.script_template())
            })
    };
    let Some(skeleton) = skeleton else {
        return Ok(Preview {
            script: None,
            note: Some(format!(
                "PSAppDeployToolkit {version} is not in the cache yet. Build once, or fetch it under Settings → PSADT."
            )),
            diagnostics,
            psadt_version: version,
            template,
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
    })
}

fn keys_of(p: &[String]) -> Vec<&str> {
    p.iter().map(String::as_str).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use adtwrap_types::{Action, App, Phase};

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
}
