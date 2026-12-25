//! Cleanup the last sandbox test suggests for what an uninstall left behind.
//!
//! A footprint names the outermost folder or key that was new in a fresh sandbox. On a real
//! computer that folder or key may well be shared (`HKLM\SOFTWARE\Classes\Installer\Products`
//! holds every MSI there is), so a container is only suggested for removal when its name is
//! the package's (vendor or app), and a single value only when its name or its key's is.
//! Services, tasks, firewall rules and machine variables the install added are the
//! package's own. Everything else is listed for the packager to judge: Add/Remove Programs
//! entries still there (the app, or a runtime it brought, is still installed: removing the
//! entry would only hide it), shared keys, and what the uninstall removed or changed.

use std::path::Path;

use adtwrap_gen::ps::quote;
use adtwrap_types::footprint::{Category, Change, FootprintLine, Verdict};
use adtwrap_types::{Action, Catalog, ParamValue, Phase, Project};
use adtwrap_workspace::Company;
use serde::Serialize;

use crate::Result;

/// A cleanup step for the uninstall, and what it removes.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct CleanupSuggestion {
    pub title: String,
    pub action: Action,
    /// How the step reads in the script.
    pub code: String,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct Cleanup {
    /// When the uninstall ran.
    pub when: String,
    pub suggestions: Vec<CleanupSuggestion>,
    /// What is left that adtwrap does not suggest removing, and why.
    pub notes: Vec<String>,
}

/// The cleanup the last uninstall in Windows Sandbox that left something behind suggests;
/// empty when the last uninstall was clean or there is none. `psadt_version` picks the
/// command catalog the steps are written with.
pub fn cleanup_suggestions(
    company: &Company,
    project_dir: &Path,
    psadt_version: &str,
) -> Result<Cleanup> {
    let pd = adtwrap_core::ProjectDir::open(project_dir)?;
    let runs = crate::test_runs(&pd.root, company);
    let Some(run) = runs
        .iter()
        .rev()
        .find(|r| r.kind.eq_ignore_ascii_case("Uninstall") && r.footprint.is_some())
    else {
        return Ok(Cleanup::default());
    };
    // An uninstall that failed left everything; that is not what to clean up after.
    if !matches!(run.exit_code, 0 | 1605 | 1641 | 3010) {
        return Ok(Cleanup {
            when: run.when.clone(),
            suggestions: Vec::new(),
            notes: vec![format!(
                "The last uninstall ended with exit code {}, so what it left is not cleanup: make the uninstall work first.",
                run.exit_code
            )],
        });
    }
    // Judged again with today's ignore lists: a run from before a noise pattern was added
    // would suggest removing Windows's own entries.
    let mut fp = run.footprint.clone().expect("checked");
    adtwrap_runner::footprint::refilter(&mut fp, &crate::footprint_ignore(company, &pd.project));
    if fp.verdict != Verdict::LeftBehind {
        return Ok(Cleanup::default());
    }
    let mut out = suggest(&pd.project, &fp.lines);
    let catalog = adtwrap_catalog::get_or_latest(psadt_version);
    for s in &mut out.suggestions {
        s.code = powershell(&s.action, catalog);
    }
    // What the uninstall already does is not suggested again.
    out.suggestions
        .retain(|s| !pd.project.uninstall.iter().any(|a| same(a, &s.action)));
    let mut seen: Vec<String> = Vec::new();
    out.suggestions.retain(|s| {
        let fresh = !seen.contains(&s.code);
        seen.push(s.code.clone());
        fresh
    });
    out.when = run.when.clone();
    Ok(out)
}

/// Adds the suggested cleanup to the package's uninstall (Post-Uninstall) and saves it;
/// what was added.
pub fn apply_cleanup(
    company: &Company,
    project_dir: &Path,
    psadt_version: &str,
) -> Result<Vec<String>> {
    // Read once more under the lock, so an edit made just before it is not written over.
    let root = adtwrap_core::ProjectDir::open(project_dir)?.root;
    let _lock = crate::hold(&root, &crate::Env::current())?;
    let cleanup = cleanup_suggestions(company, &root, psadt_version)?;
    let pd = adtwrap_core::ProjectDir::open(&root)?;
    let mut project = pd.project.clone();
    let mut added = Vec::new();
    for s in cleanup.suggestions {
        project.uninstall.push(s.action);
        added.push(s.title);
    }
    if !added.is_empty() {
        crate::project::save_project(&pd.root, &project)?;
    }
    Ok(added)
}

/// The step as the script writes it.
pub fn powershell(a: &Action, catalog: &Catalog) -> String {
    match (&a.command, &a.script) {
        (Some(c), _) => {
            let params: Vec<(String, ParamValue)> = a
                .params
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            adtwrap_gen::ps::invocation(catalog, c, &params)
        }
        (None, Some(s)) => s.clone(),
        (None, None) => String::new(),
    }
}

/// The same step, whatever its description.
fn same(a: &Action, b: &Action) -> bool {
    a.command == b.command && a.params == b.params && a.script == b.script
}

fn suggest(project: &Project, lines: &[FootprintLine]) -> Cleanup {
    let tokens = name_tokens(project);
    // A package installed for the user runs without administrator rights: it can clean
    // only its own profile, which is also the only one it wrote to.
    let for_user = !project.deployment.install_as.is_system();
    let mut out = Cleanup::default();
    // A service's own key goes with the service.
    let services: Vec<String> = lines
        .iter()
        .filter(|l| l.category == Category::Services && l.change == Change::Added)
        .map(|l| l.item.to_ascii_lowercase())
        .collect();
    let removed: Vec<&str> = lines
        .iter()
        .filter(|l| l.change == Change::Removed)
        .map(|l| l.item.as_str())
        .collect();
    if !removed.is_empty() {
        let shown = removed
            .iter()
            .take(5)
            .copied()
            .collect::<Vec<_>>()
            .join(", ");
        let more = removed.len().saturating_sub(5);
        out.notes.push(format!(
            "The uninstall removed {} entr{} that were there before the install ({shown}{}): the install took them over, so Windows's own may need putting back",
            removed.len(),
            if removed.len() == 1 { "y" } else { "ies" },
            if more > 0 { format!(" and {more} more") } else { String::new() },
        ));
    }
    for l in lines {
        match l.change {
            Change::Removed => continue,
            Change::Changed => {
                out.notes
                    .push(format!("The uninstall leaves {} changed", l.item));
                continue;
            }
            Change::Added => {}
        }
        let own = |item: &str| ours(item, &tokens);
        match l.category {
            Category::Files | Category::Shortcuts => {
                if let Some((profile_rest, leaf)) = in_profile(&l.item) {
                    if (own(leaf) || l.children == 0 && is_file(&l.item)) && for_user {
                        out.suggestions.push(CleanupSuggestion {
                            code: String::new(),
                            title: format!("Remove {profile_rest} from the user's profile"),
                            action: script(
                                &format!("Remove {profile_rest} from the user's profile"),
                                &format!(
                                    "Remove-ADTFile -LiteralPath (Join-Path -Path $env:USERPROFILE -ChildPath {}) -Recurse",
                                    quote(&profile_rest)
                                ),
                            ),
                        });
                    } else if own(leaf) || l.children == 0 && is_file(&l.item) {
                        out.suggestions.push(CleanupSuggestion {
                            code: String::new(),
                            title: format!("Remove {profile_rest} from every user profile"),
                            action: command(
                                "Remove-ADTFileFromUserProfiles",
                                &format!("Remove {profile_rest} from user profiles"),
                                &[
                                    ("LiteralPath", ParamValue::String(profile_rest.clone())),
                                    ("Recurse", ParamValue::Bool(true)),
                                ],
                            ),
                        });
                    } else {
                        out.notes.push(shared(&l.item));
                    }
                } else if is_file(&l.item) && l.children == 0 {
                    out.suggestions.push(CleanupSuggestion {
                        code: String::new(),
                        title: format!("Remove {}", l.item),
                        action: command(
                            "Remove-ADTFile",
                            &format!("Remove {}", l.item),
                            &[("LiteralPath", ParamValue::String(l.item.clone()))],
                        ),
                    });
                } else if own(leaf_of(&l.item)) {
                    out.suggestions.push(CleanupSuggestion {
                        code: String::new(),
                        title: format!("Remove the folder {}", l.item),
                        action: command(
                            "Remove-ADTFolder",
                            &format!("Remove {}", l.item),
                            &[("LiteralPath", ParamValue::String(l.item.clone()))],
                        ),
                    });
                } else {
                    out.notes.push(shared(&l.item));
                }
            }
            Category::Registry | Category::UninstallEntries => {
                let (key, value) = match l.item.split_once('|') {
                    Some((k, v)) => (k, Some(v)),
                    None => (l.item.as_str(), None),
                };
                let lower = key.to_ascii_lowercase();
                if services.iter().any(|s| {
                    lower == format!(r"hklm\system\currentcontrolset\services\{s}")
                        || lower
                            .starts_with(&format!(r"hklm\system\currentcontrolset\services\{s}\"))
                }) {
                    continue;
                }
                if l.category == Category::UninstallEntries {
                    out.notes.push(format!(
                        "{} is still in Add/Remove Programs: the app, or a runtime it brought, is still installed; uninstall it in the uninstall step rather than removing the entry",
                        key
                    ));
                    continue;
                }
                let targeted = own(leaf_of(key)) || value.is_some_and(own);
                if !targeted {
                    out.notes.push(shared(&l.item));
                    continue;
                }
                match per_user(key) {
                    Some(hkcu) if for_user => {
                        let mut params = vec![("LiteralPath", ParamValue::String(hkcu.clone()))];
                        match value {
                            Some(v) => params.push(("Name", ParamValue::String(v.to_string()))),
                            None => params.push(("Recurse", ParamValue::Bool(true))),
                        }
                        out.suggestions.push(CleanupSuggestion {
                            code: String::new(),
                            title: format!("Remove {} for the user", hkcu_title(&hkcu, value)),
                            action: command(
                                "Remove-ADTRegistryKey",
                                &format!("Remove {} for the user", hkcu_title(&hkcu, value)),
                                &params,
                            ),
                        });
                    }
                    Some(hkcu) => {
                        let mut call =
                            format!("Remove-ADTRegistryKey -LiteralPath {}", quote(&hkcu));
                        match value {
                            Some(v) => call.push_str(&format!(" -Name {}", quote(v))),
                            None => call.push_str(" -Recurse"),
                        }
                        call.push_str(" -SID $_.SID");
                        out.suggestions.push(CleanupSuggestion {
                            code: String::new(),
                            title: format!("Remove {} for every user", hkcu_title(&hkcu, value)),
                            action: script(
                                &format!("Remove {} for every user", hkcu_title(&hkcu, value)),
                                &format!("Invoke-ADTAllUsersRegistryAction -ScriptBlock {{\n    {call}\n}}"),
                            ),
                        });
                    }
                    None => {
                        let mut params = vec![("LiteralPath", ParamValue::String(key.to_string()))];
                        match value {
                            Some(v) => params.push(("Name", ParamValue::String(v.to_string()))),
                            None => params.push(("Recurse", ParamValue::Bool(true))),
                        }
                        out.suggestions.push(CleanupSuggestion {
                            code: String::new(),
                            title: format!("Remove {}", l.item),
                            action: command(
                                "Remove-ADTRegistryKey",
                                &format!("Remove {}", l.item),
                                &params,
                            ),
                        });
                    }
                }
            }
            Category::Services => {
                out.suggestions.push(CleanupSuggestion {
                    code: String::new(),
                    title: format!("Stop and delete the service {}", l.item),
                    action: script(
                        &format!("Stop and delete the service {}", l.item),
                        &format!(
                            "Stop-ADTServiceAndDependencies -Name {name}\nStart-ADTProcess -FilePath \"$env:SystemRoot\\System32\\sc.exe\" -ArgumentList @('delete', {name}) -CreateNoWindow",
                            name = quote(&l.item)
                        ),
                    ),
                });
            }
            Category::Tasks => {
                let (path, name) = match l.item.rsplit_once('\\') {
                    Some((p, n)) => (format!("{p}\\"), n.to_string()),
                    None => ("\\".to_string(), l.item.clone()),
                };
                out.suggestions.push(CleanupSuggestion {
                    code: String::new(),
                    title: format!("Remove the scheduled task {}", l.item),
                    action: script(
                        &format!("Remove the scheduled task {}", l.item),
                        &format!(
                            "Unregister-ScheduledTask -TaskPath {} -TaskName {} -Confirm:$false -ErrorAction SilentlyContinue",
                            quote(&path),
                            quote(&name)
                        ),
                    ),
                });
            }
            Category::Firewall => {
                out.suggestions.push(CleanupSuggestion {
                    code: String::new(),
                    title: format!("Remove the firewall rule {}", l.item),
                    action: script(
                        &format!("Remove the firewall rule {}", l.item),
                        &format!(
                            "Remove-NetFirewallRule -Name {} -ErrorAction SilentlyContinue",
                            quote(&l.item)
                        ),
                    ),
                });
            }
            Category::Environment => {
                out.suggestions.push(CleanupSuggestion {
                    code: String::new(),
                    title: format!("Remove the machine variable {}", l.item),
                    action: command(
                        "Remove-ADTEnvironmentVariable",
                        &format!("Remove the machine variable {}", l.item),
                        &[
                            ("Variable", ParamValue::String(l.item.clone())),
                            ("Target", ParamValue::String("Machine".into())),
                        ],
                    ),
                });
            }
        }
    }
    out
}

fn command(name: &str, description: &str, params: &[(&str, ParamValue)]) -> Action {
    let mut a = Action::command(Phase::Post, name, description);
    for (k, v) in params {
        a = a.with(k, v.clone());
    }
    a
}

fn script(description: &str, text: &str) -> Action {
    Action {
        description: Some(description.to_string()),
        phase: Phase::Post,
        script: Some(text.to_string()),
        ..Action::default()
    }
}

fn shared(item: &str) -> String {
    format!(
        "{item} was new in the sandbox but may be shared on a real computer; remove what in it is the package's by hand if it should go"
    )
}

/// Words that say whose a folder or key is: the vendor's and the app's, four letters or
/// more, without the generic ones.
fn name_tokens(project: &Project) -> Vec<String> {
    const GENERIC: &[&str] = &[
        "software",
        "corporation",
        "corp",
        "company",
        "foundation",
        "community",
        "development",
        "group",
        "media",
        "player",
        "systems",
        "technologies",
        "edition",
        "setup",
        "installer",
        "microsoft",
        "windows",
        "team",
        "the",
    ];
    let mut out = Vec::new();
    // "VLC media player": the first word of the app's name says whose, however short.
    if let Some(first) = project.app.name.split_whitespace().next() {
        let first = alnum(first);
        if first.len() >= 3 && !GENERIC.contains(&first.as_str()) {
            out.push(first);
        }
    }
    for text in [&project.app.vendor, &project.app.name] {
        let whole = alnum(text);
        if whole.len() >= 4 && !GENERIC.contains(&whole.as_str()) {
            out.push(whole);
        }
        for w in text.split(|c: char| !c.is_ascii_alphanumeric()) {
            let w = w.to_ascii_lowercase();
            if w.len() >= 4 && !GENERIC.contains(&w.as_str()) {
                out.push(w);
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Whether a folder or key name is the package's.
fn ours(name: &str, tokens: &[String]) -> bool {
    let name = alnum(name);
    tokens.iter().any(|t| name.contains(t.as_str()))
}

fn alnum(s: &str) -> String {
    s.chars()
        .filter(char::is_ascii_alphanumeric)
        .collect::<String>()
        .to_ascii_lowercase()
}

fn leaf_of(path: &str) -> &str {
    path.rsplit('\\').next().unwrap_or(path)
}

/// A file rather than a folder, by its name: `plugins.dat`, `App.lnk`.
fn is_file(path: &str) -> bool {
    leaf_of(path)
        .rsplit_once('.')
        .is_some_and(|(stem, ext)| !stem.is_empty() && (1..=5).contains(&ext.len()))
}

/// `C:\Users\<user>\AppData\Local\X` → (`AppData\Local\X`, `X`).
fn in_profile(path: &str) -> Option<(String, &str)> {
    let lower = path.to_ascii_lowercase();
    let rest = lower.strip_prefix(r"c:\users\")?;
    let (user, _) = rest.split_once('\\')?;
    if user == "public" {
        return None;
    }
    let start = r"c:\users\".len() + user.len() + 1;
    Some((path[start..].to_string(), leaf_of(path)))
}

/// `HKU\<sid>\Software\X` → `HKCU\Software\X`; `HKU\<sid>_Classes\X` → `HKCU\Software\Classes\X`.
fn per_user(key: &str) -> Option<String> {
    let rest = key
        .strip_prefix(r"HKU\")
        .or_else(|| key.strip_prefix(r"hku\"))?;
    let (hive, sub) = rest.split_once('\\').unwrap_or((rest, ""));
    if hive.to_ascii_lowercase().ends_with("_classes") {
        Some(
            format!(r"HKCU\Software\Classes\{sub}")
                .trim_end_matches('\\')
                .to_string(),
        )
    } else {
        Some(format!(r"HKCU\{sub}").trim_end_matches('\\').to_string())
    }
}

fn hkcu_title(key: &str, value: Option<&str>) -> String {
    match value {
        Some(v) => format!("{key}|{v}"),
        None => key.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(change: Change, category: Category, item: &str, children: u32) -> FootprintLine {
        FootprintLine {
            change,
            category,
            item: item.into(),
            detail: String::new(),
            children,
        }
    }

    fn project(vendor: &str, name: &str) -> Project {
        Project::new(adtwrap_types::App::new(vendor, name, "1.0"))
    }

    #[test]
    fn only_what_is_the_packages_is_removed() {
        use Category::*;
        use Change::*;
        let lines = [
            line(Added, Files, r"C:\Program Files\VideoLAN", 0),
            line(Added, Files, r"C:\Program Files\plugins.dat", 0),
            line(
                Added,
                Registry,
                r"HKLM\SOFTWARE\Classes\Installer\Products",
                76,
            ),
            line(Added, Registry, r"HKLM\SOFTWARE\Clients\Media", 0),
            line(
                Added,
                Registry,
                r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Run|VLC",
                0,
            ),
            line(Added, Services, "CdRomArbiterService", 0),
            line(
                Added,
                Registry,
                r"HKLM\SYSTEM\CurrentControlSet\Services\CdRomArbiterService",
                7,
            ),
            line(Removed, Registry, r"HKLM\SOFTWARE\Classes\.3g2", 7),
            line(Added, Registry, r"HKU\S-1-5-21-1_Classes\.ascx", 1),
            line(
                Added,
                Files,
                r"C:\Users\WDAGUtilityAccount\AppData\Local\VideoLAN",
                3,
            ),
        ];
        let c = suggest(&project("VideoLAN", "VLC media player"), &lines);
        let titles: Vec<&str> = c.suggestions.iter().map(|s| s.title.as_str()).collect();
        assert_eq!(
            titles,
            [
                r"Remove the folder C:\Program Files\VideoLAN",
                r"Remove C:\Program Files\plugins.dat",
                r"Remove HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Run|VLC",
                "Stop and delete the service CdRomArbiterService",
                r"Remove AppData\Local\VideoLAN from every user profile",
            ],
            "{c:#?}"
        );
        assert!(c.suggestions.iter().all(|s| s.action.phase == Phase::Post));
        // Shared keys and what the uninstall removed are left to the packager.
        assert_eq!(c.notes.len(), 4, "{:#?}", c.notes);
        assert!(c.notes[0].starts_with("The uninstall removed 1 entry"));
        assert!(c.notes.iter().any(|n| n.contains(r"Installer\Products")));
        assert!(
            c.notes
                .iter()
                .any(|n| n.contains(".3g2") && n.contains("removed"))
        );
    }

    #[test]
    fn shared_bookkeeping_and_runtimes_are_left_alone() {
        use Category::*;
        let lines = [
            line(
                Change::Added,
                UninstallEntries,
                r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{37B8F9C7}",
                25,
            ),
            line(
                Change::Added,
                Registry,
                r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\SharedDLLs|C:\Windows\system32\mfc110.dll",
                0,
            ),
            line(Change::Added, Registry, r"HKLM\SOFTWARE\Autodesk", 3),
        ];
        let c = suggest(&project("Autodesk, Inc", "Meshmixer"), &lines);
        let titles: Vec<&str> = c.suggestions.iter().map(|s| s.title.as_str()).collect();
        assert_eq!(titles, [r"Remove HKLM\SOFTWARE\Autodesk"]);
        assert_eq!(c.notes.len(), 2);
        assert!(c.notes[0].contains("Add/Remove Programs"));
    }

    #[test]
    fn per_user_keys_go_through_every_profile() {
        let lines = [line(
            Change::Added,
            Category::Registry,
            r"HKU\S-1-5-21-1\Software\Martin Prikryl",
            5,
        )];
        let c = suggest(&project("Martin Prikryl", "WinSCP"), &lines);
        let script = c.suggestions[0].action.script.as_deref().unwrap();
        assert!(script.contains(r"Remove-ADTRegistryKey -LiteralPath 'HKCU\Software\Martin Prikryl' -Recurse -SID $_.SID"), "{script}");
        assert!(script.starts_with("Invoke-ADTAllUsersRegistryAction"));
    }

    /// Installed for the user, the package can only reach that user's profile and HKCU.
    #[test]
    fn a_package_installed_for_the_user_cleans_its_own_profile() {
        let mut p = project("Microsoft", "Code");
        p.deployment.install_as = adtwrap_types::InstallAs::User;
        let lines = [
            line(
                Change::Added,
                Category::Registry,
                r"HKU\S-1-5-21-1\Software\Microsoft\Code",
                5,
            ),
            line(
                Change::Added,
                Category::Files,
                r"C:\Users\pat\AppData\Roaming\Code",
                40,
            ),
        ];
        let c = suggest(&p, &lines);
        assert_eq!(c.suggestions.len(), 2, "{:#?}", c.suggestions);
        let key = &c.suggestions[0].action;
        assert_eq!(key.command.as_deref(), Some("Remove-ADTRegistryKey"));
        assert_eq!(
            key.params["LiteralPath"].as_str(),
            Some(r"HKCU\Software\Microsoft\Code")
        );
        let files = c.suggestions[1].action.script.as_deref().unwrap();
        assert!(
            files.contains(r"Join-Path -Path $env:USERPROFILE -ChildPath 'AppData\Roaming\Code'"),
            "{files}"
        );
        assert!(c.suggestions.iter().all(|s| {
            s.action
                .script
                .as_deref()
                .is_none_or(|t| !t.contains("AllUsers"))
        }));
    }

    #[test]
    fn names_with_quotes_stay_quoted() {
        let lines = [line(Change::Added, Category::Services, "Evil’;calc;’", 0)];
        let c = suggest(&project("V", "App"), &lines);
        let script = c.suggestions[0].action.script.as_deref().unwrap();
        assert!(script.contains("'Evil’’;calc;’’'"), "{script}");
    }
}
