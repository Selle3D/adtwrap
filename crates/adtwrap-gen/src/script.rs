//! `Invoke-AppDeployToolkit.ps1`: the template's own script with the project spliced in.
//!
//! Only three things are replaced: the `$adtSession` hashtable, the three
//! `*-ADTDeployment` functions, and the defaults of a few `param()` entries. The
//! Initialization and Invocation sections stay exactly as the PSADT version (or the
//! company template) wrote them, so the script always matches the toolkit it ships with.

use adtwrap_types::{
    Action, ApplicationType, Behaviour, Catalog, DeployMode, DeploymentKind, Phase, Project,
    UpgradeRule,
};
use serde::Serialize;

use crate::Error;
use crate::ps::{comment, comment_lines, int_array, invocation, processes, quote};

/// Lines of the generated script that belong to one part of the project, so a window can
/// highlight them. Lines are 1-based and inclusive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Span {
    /// `session`, `behaviour`, `install[0]`, `uninstall[2]`, ...
    pub id: String,
    pub start: usize,
    pub end: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct Script {
    pub text: String,
    pub spans: Vec<Span>,
}

pub struct ScriptOptions<'a> {
    /// `AppScriptDate`, `yyyy-MM-dd`.
    pub date: &'a str,
    /// Written into the header comment.
    pub generator: &'a str,
}

pub fn render(
    template: &str,
    project: &Project,
    catalog: &Catalog,
    opts: &ScriptOptions<'_>,
) -> Result<Script, Error> {
    let eol = if template.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut lines: Vec<String> = template.lines().map(str::to_string).collect();

    set_param_defaults(&mut lines, project);

    // Functions first, from the bottom up, so earlier line numbers stay valid.
    let mut blocks: Vec<(usize, usize, Vec<Line>)> = Vec::new();
    for kind in DeploymentKind::ALL {
        let name = format!("function {}-ADTDeployment", kind.psadt());
        let (start, end) = find_block(&lines, |l| l.trim_end() == name)
            .ok_or_else(|| Error::Template(format!("the template has no `{name}`")))?;
        blocks.push((start, end, deployment_function(kind, project, catalog)));
    }
    let (start, end) = find_block(&lines, |l| {
        l.trim_start().starts_with("$adtSession = @{") && !l.starts_with(' ')
    })
    .ok_or_else(|| Error::Template("the template has no `$adtSession = @{` block".into()))?;
    let keep: Vec<String> = lines[start..=end]
        .iter()
        .filter(|l| l.trim_start().starts_with("DeployAppScript"))
        .cloned()
        .collect();
    blocks.push((start, end, session_block(project, opts, &keep)));
    blocks.sort_by_key(|b| std::cmp::Reverse(b.0));

    let mut tagged: Vec<Line> = lines
        .into_iter()
        .map(|t| Line { text: t, tag: None })
        .collect();
    for (start, end, replacement) in blocks {
        tagged.splice(start..=end, replacement);
    }

    let mut spans: Vec<Span> = Vec::new();
    for (i, line) in tagged.iter().enumerate() {
        let Some(tag) = &line.tag else { continue };
        match spans.last_mut() {
            Some(s) if &s.id == tag && s.end == i => s.end = i + 1,
            _ => spans.push(Span {
                id: tag.clone(),
                start: i + 1,
                end: i + 1,
            }),
        }
    }
    let mut text = tagged
        .into_iter()
        .map(|l| l.text)
        .collect::<Vec<_>>()
        .join(eol);
    text.push_str(eol);
    let _ = opts.generator;
    Ok(Script { text, spans })
}

struct Line {
    text: String,
    tag: Option<String>,
}

fn line(text: impl Into<String>) -> Line {
    Line {
        text: text.into(),
        tag: None,
    }
}

fn tagged(tag: &str, text: impl Into<String>) -> Line {
    Line {
        text: text.into(),
        tag: Some(tag.to_string()),
    }
}

/// From the line `start` matches to the next line that is exactly `}` at column 0.
fn find_block(lines: &[String], start: impl Fn(&str) -> bool) -> Option<(usize, usize)> {
    let s = lines.iter().position(|l| start(l))?;
    let e = lines[s..].iter().position(|l| l.trim_end() == "}")? + s;
    Some((s, e))
}

/// Defaults for parameters the template declares in `param()`; putting these in
/// `$adtSession` as well would pass them twice when given on the command line.
fn set_param_defaults(lines: &mut [String], project: &Project) {
    let d = &project.deployment;
    for l in lines.iter_mut() {
        let t = l.trim();
        if t == "[System.String]$DeployMode," && d.deploy_mode != DeployMode::Auto {
            *l = l.replace(
                "$DeployMode,",
                &format!("$DeployMode = {},", quote(d.deploy_mode.psadt())),
            );
        } else if t == "[System.Management.Automation.SwitchParameter]$SuppressRebootPassThru,"
            && d.suppress_reboot_exit_code
        {
            *l = l.replace(
                "$SuppressRebootPassThru,",
                "$SuppressRebootPassThru = $true,",
            );
        } else if t == "[System.Management.Automation.SwitchParameter]$TerminalServerMode,"
            && d.terminal_server_mode
        {
            *l = l.replace("$TerminalServerMode,", "$TerminalServerMode = $true,");
        }
    }
}

fn session_block(p: &Project, opts: &ScriptOptions<'_>, keep: &[String]) -> Vec<Line> {
    let a = &p.app;
    let d = &p.deployment;
    fn t(s: impl Into<String>) -> Line {
        tagged("session", s)
    }
    let mut out = vec![
        t("$adtSession = @{"),
        t(
            "    # App variables. Generated by adtwrap from adtwrap.toml; edit the project, not this block.",
        ),
        t(format!("    AppVendor = {}", quote(&a.vendor))),
        t(format!("    AppName = {}", quote(&a.name))),
        t(format!("    AppVersion = {}", quote(&a.version))),
        t(format!("    AppArch = {}", quote(a.arch.as_str()))),
        t(format!("    AppLang = {}", quote(&a.lang))),
        t(format!("    AppRevision = {}", quote(&a.revision))),
        t(format!(
            "    AppSuccessExitCodes = {}",
            int_array(&d.success_exit_codes)
        )),
        t(format!(
            "    AppRebootExitCodes = {}",
            int_array(&d.reboot_exit_codes)
        )),
        tagged(
            "behaviour",
            format!(
                "    AppProcessesToClose = {}",
                processes(&p.behaviour.processes_to_close)
            ),
        ),
        t(format!(
            "    AppScriptVersion = {}",
            quote(&a.script_version)
        )),
        t(format!("    AppScriptDate = {}", quote(opts.date))),
        t(format!(
            "    AppScriptAuthor = {}",
            quote(a.author.as_deref().unwrap_or(""))
        )),
        t(format!(
            "    RequireAdmin = {}",
            if d.require_admin { "$true" } else { "$false" }
        )),
        t(""),
        t("    # Install Titles (Only set here to override defaults set by the toolkit)."),
        t(format!(
            "    InstallName = {}",
            quote(d.install_name.as_deref().unwrap_or(""))
        )),
        t(format!(
            "    InstallTitle = {}",
            quote(d.install_title.as_deref().unwrap_or(""))
        )),
    ];
    let mut session = Vec::new();
    if !d.oobe_detection {
        session.push("    NoOobeDetection = $true");
    }
    if !d.session_detection {
        session.push("    NoSessionDetection = $true");
    }
    if d.mount_wim {
        session.push("    ForceWimDetection = $true");
    }
    if !session.is_empty() {
        out.push(t(""));
        out.push(t("    # Session behaviour."));
        out.extend(session.into_iter().map(t));
    }
    out.push(t(""));
    out.push(t("    # Script variables."));
    out.extend(keep.iter().map(|k| t(k.as_str())));
    out.push(t("}"));
    out
}

fn phase_names(kind: DeploymentKind) -> [&'static str; 3] {
    match kind {
        DeploymentKind::Install => ["Pre-Install", "Install", "Post-Install"],
        DeploymentKind::Uninstall => ["Pre-Uninstall", "Uninstall", "Post-Uninstallation"],
        DeploymentKind::Repair => ["Pre-Repair", "Repair", "Post-Repair"],
    }
}

fn deployment_function(kind: DeploymentKind, p: &Project, catalog: &Catalog) -> Vec<Line> {
    let mut out = vec![
        line(format!("function {}-ADTDeployment", kind.psadt())),
        line("{"),
        line("    [CmdletBinding()]"),
        line("    param"),
        line("    ("),
        line("    )"),
    ];
    let names = phase_names(kind);
    for (phase, name) in Phase::ALL.into_iter().zip(names) {
        out.push(line(""));
        out.push(line(
            "    ##================================================",
        ));
        out.push(line(format!("    ## MARK: {name}")));
        out.push(line(
            "    ##================================================",
        ));
        out.push(line(match phase {
            Phase::Pre => "    $adtSession.InstallPhase = \"Pre-$($adtSession.DeploymentType)\"",
            Phase::Main => "    $adtSession.InstallPhase = $adtSession.DeploymentType",
            Phase::Post => "    $adtSession.InstallPhase = \"Post-$($adtSession.DeploymentType)\"",
        }));
        if phase == Phase::Pre {
            out.extend(pre_behaviour(kind, &p.behaviour));
            if kind == DeploymentKind::Install {
                out.extend(upgrade(&p.upgrade));
            }
        }
        for (i, action) in p
            .actions(kind)
            .iter()
            .enumerate()
            .filter(|(_, a)| a.phase == phase)
        {
            out.push(line(""));
            out.extend(render_action(
                &format!("{}[{i}]", kind.key()),
                action,
                catalog,
            ));
        }
        if phase == Phase::Post && kind == DeploymentKind::Install {
            out.extend(post_behaviour(&p.behaviour));
        }
    }
    out.push(line("}"));
    out
}

/// Removes earlier versions, after the welcome dialog has closed the applications.
fn upgrade(rules: &[UpgradeRule]) -> Vec<Line> {
    let mut out = Vec::new();
    for (i, rule) in rules.iter().enumerate() {
        let id = format!("upgrade[{i}]");
        let (description, calls) = match rule {
            UpgradeRule::ProductCode {
                product_code,
                description,
            } => (
                description
                    .clone()
                    .unwrap_or_else(|| format!("Remove the earlier version {product_code}")),
                vec![format!(
                    "    Uninstall-ADTApplication -ProductCode {}",
                    quote(product_code)
                )],
            ),
            UpgradeRule::Name {
                name,
                name_match,
                application_type,
                older_than,
                exe_arguments,
                description,
            } => {
                let older_than = older_than.as_deref().filter(|v| !v.trim().is_empty());
                let args = exe_arguments.as_deref().filter(|a| !a.trim().is_empty());
                // PSADT passes ArgumentList on to msiexec too, where it replaces the silent
                // defaults: with arguments, MSI and EXE entries are removed by separate calls.
                let types = match (*application_type, args) {
                    (ApplicationType::All, Some(a)) => {
                        vec![
                            (ApplicationType::Msi, None),
                            (ApplicationType::Exe, Some(a)),
                        ]
                    }
                    (ApplicationType::Exe, a) => vec![(ApplicationType::Exe, a)],
                    (ty, _) => vec![(ty, None)],
                };
                let calls = types
                    .into_iter()
                    .map(|(ty, args)| {
                        let mut call = format!(
                            "    Uninstall-ADTApplication -Name {} -NameMatch '{}'",
                            quote(name),
                            name_match.psadt()
                        );
                        if ty != ApplicationType::All {
                            call.push_str(&format!(" -ApplicationType '{}'", ty.psadt()));
                        }
                        if let Some(args) = args {
                            call.push_str(&format!(" -ArgumentList {}", quote(args)));
                        }
                        if let Some(v) = older_than {
                            // Both sides padded to four parts, as [version]'24.9' is older than
                            // '24.9.0.0'. A display version that is not a version is left alone.
                            call.push_str(&format!(
                                " -FilterScript {{ try {{ $v = [System.Version]$_.DisplayVersion; [System.Version]::new($v.Major, $v.Minor, [System.Math]::Max($v.Build, 0), [System.Math]::Max($v.Revision, 0)) -lt [System.Version]{} }} catch {{ $false }} }}",
                                quote(&four_parts(v))
                            ));
                        }
                        call
                    })
                    .collect();
                let what = match older_than {
                    Some(v) => format!("Remove versions of {name} older than {v}"),
                    None => format!("Remove installed versions of {name}"),
                };
                (description.clone().unwrap_or(what), calls)
            }
        };
        out.push(tagged(&id, String::new()));
        out.push(tagged(&id, format!("    ## {}", comment(&description))));
        out.extend(calls.into_iter().map(|c| tagged(&id, c)));
    }
    out
}

/// `24.09` as `24.09.0.0`, to compare with a display version padded the same way.
fn four_parts(v: &str) -> String {
    let v = v.trim();
    format!(
        "{v}{}",
        ".0".repeat(4usize.saturating_sub(v.split('.').count()))
    )
}

fn pre_behaviour(kind: DeploymentKind, b: &Behaviour) -> Vec<Line> {
    let t = |s: String| tagged("behaviour", s);
    let mut out = Vec::new();
    let has_procs = !b.processes_to_close.is_empty();
    let mut call = String::from("    Show-ADTInstallationWelcome");
    if has_procs {
        call.push_str(" -CloseProcesses $adtSession.AppProcessesToClose");
    }
    if kind == DeploymentKind::Install && b.show_welcome {
        if b.allow_defer {
            call.push_str(" -AllowDefer");
            match b.defer_days {
                Some(days) => call.push_str(&format!(" -DeferDays {days}")),
                None => call.push_str(&format!(" -DeferTimes {}", b.defer_times)),
            }
        }
        if has_procs {
            call.push_str(&format!(" -CloseProcessesCountdown {}", b.close_countdown));
        }
        for (on, flag) in [
            (b.persist_prompt, " -PersistPrompt"),
            (b.check_disk_space, " -CheckDiskSpace"),
            (b.minimize_windows, " -MinimizeWindows"),
            (b.block_execution && has_procs, " -BlockExecution"),
            (
                b.custom_message.as_deref().is_some_and(|m| !m.is_empty()),
                " -CustomText",
            ),
        ] {
            if on {
                call.push_str(flag);
            }
        }
        out.push(t(String::new()));
        out.push(t(
            "    ## Show the welcome dialog and close the applications that must not run.".into(),
        ));
        out.push(t(call));
    } else if has_procs {
        if kind == DeploymentKind::Install {
            call.push_str(" -Silent");
        } else {
            call.push_str(&format!(" -CloseProcessesCountdown {}", b.close_countdown));
        }
        out.push(t(String::new()));
        out.push(t("    ## Close the applications that must not run.".into()));
        out.push(t(call));
    }
    if b.show_progress {
        out.push(t(String::new()));
        out.push(t("    Show-ADTInstallationProgress".into()));
    }
    out
}

fn post_behaviour(b: &Behaviour) -> Vec<Line> {
    let t = |s: String| tagged("behaviour", s);
    let mut out = Vec::new();
    if b.show_completion {
        let message = b
            .completion_message
            .as_deref()
            .unwrap_or("The installation is complete.");
        out.push(t(String::new()));
        out.push(t(format!(
            "    Show-ADTInstallationPrompt -Message {} -ButtonRightText 'OK' -NoWait",
            quote(message)
        )));
    }
    if b.restart_prompt {
        let mut call = String::from("    Show-ADTInstallationRestartPrompt");
        match b.restart_countdown {
            Some(s) => call.push_str(&format!(" -CountdownSeconds {s}")),
            None => call.push_str(" -NoCountdown"),
        }
        out.push(t(String::new()));
        out.push(t(call));
    }
    out
}

fn render_action(id: &str, action: &Action, catalog: &Catalog) -> Vec<Line> {
    let mut body: Vec<String> = match (&action.command, &action.script) {
        (Some(cmd), _) => {
            let params: Vec<_> = action
                .params
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            vec![invocation(catalog, cmd, &params)]
        }
        (None, Some(script)) => script.lines().map(|l| l.trim_end().to_string()).collect(),
        (None, None) => Vec::new(),
    };
    while body.last().is_some_and(String::is_empty) {
        body.pop();
    }
    let description = action.description.as_deref().unwrap_or("");

    if action.continue_on_error {
        let mut wrapped = vec!["try".to_string(), "{".to_string()];
        wrapped.extend(body.iter().map(|l| indent(l, 4)));
        wrapped.extend([
            "}".to_string(),
            "catch".to_string(),
            "{".to_string(),
            format!(
                "    Write-ADTLogEntry -Message (\"{{0}} failed and was skipped: {{1}}\" -f {}, $_.Exception.Message) -Severity 2",
                quote(if description.is_empty() { id } else { description })
            ),
            "}".to_string(),
        ]);
        body = wrapped;
    }
    if let Some(cond) = action.condition.as_deref().filter(|c| !c.trim().is_empty()) {
        let mut wrapped = vec![format!("if ({cond})"), "{".to_string()];
        wrapped.extend(body.iter().map(|l| indent(l, 4)));
        wrapped.push("}".to_string());
        body = wrapped;
    }

    let mut out = Vec::new();
    if !description.is_empty() {
        out.push(tagged(id, format!("    ## {}", comment(description))));
    }
    for l in body {
        if action.enabled {
            out.push(tagged(id, indent(&l, 4).trim_end().to_string()));
        } else {
            // A value or condition can hold a line break; each line it makes is commented.
            for c in comment_lines(&l, "    # [disabled] ") {
                out.push(tagged(id, c.trim_end().to_string()));
            }
        }
    }
    out
}

fn indent(line: &str, n: usize) -> String {
    if line.is_empty() {
        String::new()
    } else {
        format!("{}{line}", " ".repeat(n))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use adtwrap_types::{App, NameMatch};

    const TEMPLATE: &str =
        include_str!("../tests/fixtures/psadt-4.1.8-Invoke-AppDeployToolkit.ps1");

    fn render_project(p: &Project) -> Script {
        let cat = adtwrap_catalog::get_or_latest("4.1.8");
        render(
            TEMPLATE,
            p,
            cat,
            &ScriptOptions {
                date: "2026-10-18",
                generator: "t",
            },
        )
        .unwrap()
    }

    #[test]
    fn line_breaks_in_values_stay_commented() {
        let mut p = Project::new(App::new("McDonald’s", "X’;iex('calc');’", "1.0"));
        p.upgrade.push(UpgradeRule::ProductCode {
            product_code: "{00000000-0000-0000-0000-000000000000}".into(),
            description: Some("Old\r\niex('calc')\rmore".into()),
        });
        p.install.push(
            Action::command(
                Phase::Main,
                "Remove-ADTFile",
                "Copy\r\niex('calc')\r#> <# x",
            )
            .with("Path", "X‘;iex('calc');‘"),
        );
        let mut script = Action {
            description: Some("Disabled\niex('calc')".into()),
            phase: Phase::Post,
            condition: Some("Test-Path 'a'\niex('calc')".into()),
            script: Some("Remove-Item 'a'\r\niex('calc')\riex('calc')".into()),
            ..Action::default()
        };
        script.enabled = false;
        p.install.push(script);
        let mut command = Action::command(Phase::Post, "Remove-ADTFile", "Disabled command")
            .with("Path", "a\r\niex('calc')\nb");
        command.enabled = false;
        p.install.push(command);

        let out = render_project(&p);
        let lines: Vec<&str> = out.text.lines().collect();
        for id in ["install[1]", "install[2]"] {
            let span = out.spans.iter().find(|s| s.id == id).unwrap();
            for l in &lines[span.start - 1..span.end] {
                assert!(
                    l.starts_with("    ## ") || l.starts_with("    # [disabled]"),
                    "{id}: {l:?}"
                );
            }
        }
        assert!(
            lines.contains(&"    ## Copy  iex('calc')   x"),
            "{}",
            out.text
        );
        assert!(lines.contains(&"    ## Old  iex('calc') more"));
        assert!(lines.contains(&"    # [disabled] iex('calc')"));

        let Some(parsed) = crate::ps::parsed::parse(&out.text) else {
            return;
        };
        assert_eq!(parsed.errors, Vec::<String>::new());
        assert!(
            !parsed
                .commands
                .iter()
                .any(|c| c.eq_ignore_ascii_case("iex")),
            "{:?}",
            parsed.commands
        );
        for v in ["McDonald’s", "X’;iex('calc');’", "X‘;iex('calc');‘"] {
            assert!(parsed.strings.iter().any(|s| s == v), "{v}");
        }
    }

    #[test]
    fn upgrade_arguments_only_reach_exe_removals() {
        let mut p = Project::new(App::new("V", "App", "2.0"));
        for ty in [
            ApplicationType::All,
            ApplicationType::Msi,
            ApplicationType::Exe,
        ] {
            p.upgrade.push(UpgradeRule::Name {
                name: "App".into(),
                name_match: NameMatch::Contains,
                application_type: ty,
                older_than: Some("2.0".into()),
                exe_arguments: Some("/S".into()),
                description: None,
            });
        }
        let out = render_project(&p);
        let calls: Vec<&str> = out
            .text
            .lines()
            .filter(|l| l.contains("Uninstall-ADTApplication -Name"))
            .collect();
        assert_eq!(calls.len(), 4, "{calls:#?}");
        let msi = |l: &&str| l.contains("-ApplicationType 'MSI'") && !l.contains("-ArgumentList");
        let exe = |l: &&str| l.contains("-ApplicationType 'EXE' -ArgumentList '/S'");
        assert!(msi(&calls[0]) && exe(&calls[1]) && msi(&calls[2]) && exe(&calls[3]));
        assert!(
            calls
                .iter()
                .all(|l| l.contains("-lt [System.Version]'2.0.0.0'"))
        );
    }
}
