//! `Invoke-AppDeployToolkit.ps1`: the template's own script with the project spliced in.
//!
//! Only three things are replaced: the `$adtSession` hashtable, the three
//! `*-ADTDeployment` functions, and the defaults of a few `param()` entries. The
//! Initialization and Invocation sections stay exactly as the PSADT version (or the
//! company template) wrote them, so the script always matches the toolkit it ships with.

use adtwrap_types::{
    Action, ApplicationType, Behaviour, Catalog, DeployMode, DeploymentKind, Phase, Project,
    UpgradeRule, WelcomeCountdown,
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

/// Lines written from one field of the project, so a window can mark what an edit of
/// that field changed. `key` names the field the way validation does (`app.vendor`,
/// `deployment.deploy_mode`, `install[3].params.Path`, `upgrade[0].name`). Lines are
/// 1-based and inclusive, like [`Span`]. A key can have several spans (one per
/// deployment function, say), and a line can be in the spans of several keys.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FieldSpan {
    pub key: String,
    pub start: usize,
    pub end: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct Script {
    pub text: String,
    pub spans: Vec<Span>,
    pub fields: Vec<FieldSpan>,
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

    let defaults = set_param_defaults(&mut lines, project);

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
        .map(|t| Line {
            text: t,
            tag: None,
            fields: Vec::new(),
        })
        .collect();
    // `param()` is above every replaced block, so these indexes are still right.
    for (i, key) in defaults {
        tagged[i].fields.push(key.to_string());
    }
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
    let fields = field_spans(&tagged);
    let mut text = tagged
        .into_iter()
        .map(|l| l.text)
        .collect::<Vec<_>>()
        .join(eol);
    text.push_str(eol);
    Ok(Script {
        text,
        spans,
        fields,
    })
}

struct Line {
    text: String,
    tag: Option<String>,
    /// The fields the line is written from, as [`FieldSpan::key`].
    fields: Vec<String>,
}

impl Line {
    fn fields<S: Into<String>>(mut self, keys: impl IntoIterator<Item = S>) -> Self {
        self.fields.extend(keys.into_iter().map(Into::into));
        self
    }
}

fn line(text: impl Into<String>) -> Line {
    Line {
        text: text.into(),
        tag: None,
        fields: Vec::new(),
    }
}

fn tagged(tag: &str, text: impl Into<String>) -> Line {
    Line {
        text: text.into(),
        tag: Some(tag.to_string()),
        fields: Vec::new(),
    }
}

/// One span per run of adjacent lines with the same key. A line whose text holds a line
/// break (a value with one in it) counts as the lines it makes.
fn field_spans(lines: &[Line]) -> Vec<FieldSpan> {
    let mut out = crate::tagged::Spans::default();
    let mut n = 1;
    for l in lines {
        let start = n;
        let end = n + l.text.matches('\n').count();
        for key in &l.fields {
            out.add(key, start, end);
        }
        n = end + 1;
    }
    out.into_vec()
}

/// What a script skeleton lacks for [`render`] to fill it in: the three deployment
/// functions and the `$adtSession` block. Empty when it has them all.
pub fn skeleton_problems(text: &str) -> Vec<String> {
    let lines: Vec<String> = text.lines().map(str::to_string).collect();
    let mut out = Vec::new();
    for kind in DeploymentKind::ALL {
        let name = format!("function {}-ADTDeployment", kind.psadt());
        if find_block(&lines, |l| l.trim_end() == name).is_none() {
            out.push(format!("the script has no `{name}` ending in a `}}` line"));
        }
    }
    if find_block(&lines, |l| {
        l.trim_start().starts_with("$adtSession = @{") && !l.starts_with(' ')
    })
    .is_none()
    {
        out.push("the script has no `$adtSession = @{` block at the start of a line".into());
    }
    out
}

fn find_block(lines: &[String], start: impl Fn(&str) -> bool) -> Option<(usize, usize)> {
    let s = lines.iter().position(|l| start(l))?;
    let e = lines[s..].iter().position(|l| l.trim_end() == "}")? + s;
    Some((s, e))
}

/// Defaults for parameters the template declares in `param()`; putting these in
/// `$adtSession` as well would pass them twice when given on the command line. Returns
/// the index of each parameter line and the field it is written from, set or not.
fn set_param_defaults(lines: &mut [String], project: &Project) -> Vec<(usize, &'static str)> {
    let d = &project.deployment;
    let mut at = Vec::new();
    for (i, l) in lines.iter_mut().enumerate() {
        let t = l.trim();
        if t == "[System.String]$DeployMode," {
            at.push((i, "deployment.deploy_mode"));
            if d.deploy_mode != DeployMode::Auto {
                *l = l.replace(
                    "$DeployMode,",
                    &format!("$DeployMode = {},", quote(d.deploy_mode.psadt())),
                );
            }
        } else if t == "[System.Management.Automation.SwitchParameter]$SuppressRebootPassThru," {
            at.push((i, "deployment.suppress_reboot_exit_code"));
            if d.suppress_reboot_exit_code {
                *l = l.replace(
                    "$SuppressRebootPassThru,",
                    "$SuppressRebootPassThru = $true,",
                );
            }
        } else if t == "[System.Management.Automation.SwitchParameter]$TerminalServerMode," {
            at.push((i, "deployment.terminal_server_mode"));
            if d.terminal_server_mode {
                *l = l.replace("$TerminalServerMode,", "$TerminalServerMode = $true,");
            }
        }
    }
    at
}

fn session_block(p: &Project, opts: &ScriptOptions<'_>, keep: &[String]) -> Vec<Line> {
    let a = &p.app;
    let d = &p.deployment;
    fn t(s: impl Into<String>) -> Line {
        tagged("session", s)
    }
    // A line written from one field.
    fn f(key: &str, s: impl Into<String>) -> Line {
        t(s).fields([key])
    }
    let procs = &p.behaviour.processes_to_close;
    let mut out = vec![
        t("$adtSession = @{"),
        t(
            "    # App variables. Generated by adtwrap from adtwrap.toml; edit the project, not this block.",
        ),
        f(
            "app.vendor",
            format!("    AppVendor = {}", quote(&a.vendor)),
        ),
        f("app.name", format!("    AppName = {}", quote(&a.name))),
        f(
            "app.version",
            format!("    AppVersion = {}", quote(&a.version)),
        ),
        f(
            "app.arch",
            format!("    AppArch = {}", quote(a.arch.as_str())),
        ),
        f("app.lang", format!("    AppLang = {}", quote(&a.lang))),
        f(
            "app.revision",
            format!("    AppRevision = {}", quote(&a.revision)),
        ),
        f(
            "deployment.success_exit_codes",
            format!(
                "    AppSuccessExitCodes = {}",
                int_array(&d.success_exit_codes)
            ),
        ),
        f(
            "deployment.reboot_exit_codes",
            format!(
                "    AppRebootExitCodes = {}",
                int_array(&d.reboot_exit_codes)
            ),
        ),
        tagged(
            "behaviour",
            format!("    AppProcessesToClose = {}", processes(procs)),
        )
        .fields(
            std::iter::once("behaviour.processes_to_close".to_string())
                .chain((0..procs.len()).map(|i| format!("behaviour.processes_to_close[{i}]"))),
        ),
        f(
            "app.script_version",
            format!("    AppScriptVersion = {}", quote(&a.script_version)),
        ),
        t(format!("    AppScriptDate = {}", quote(opts.date))),
        f(
            "app.author",
            format!(
                "    AppScriptAuthor = {}",
                quote(a.author.as_deref().unwrap_or(""))
            ),
        ),
        f(
            "deployment.require_admin",
            format!(
                "    RequireAdmin = {}",
                if d.require_admin { "$true" } else { "$false" }
            ),
        ),
        t(""),
        t("    # Install Titles (Only set here to override defaults set by the toolkit)."),
        f(
            "deployment.install_name",
            format!(
                "    InstallName = {}",
                quote(d.install_name.as_deref().unwrap_or(""))
            ),
        ),
        f(
            "deployment.install_title",
            format!(
                "    InstallTitle = {}",
                quote(d.install_title.as_deref().unwrap_or(""))
            ),
        ),
    ];
    const SESSION: [&str; 3] = [
        "deployment.oobe_detection",
        "deployment.session_detection",
        "deployment.mount_wim",
    ];
    let mut session = Vec::new();
    if !d.oobe_detection {
        session.push((SESSION[0], "    NoOobeDetection = $true"));
    }
    if !d.session_detection {
        session.push((SESSION[1], "    NoSessionDetection = $true"));
    }
    if d.mount_wim {
        session.push((SESSION[2], "    ForceWimDetection = $true"));
    }
    if !session.is_empty() {
        // The heading comes and goes with any of the three.
        out.push(t("").fields(SESSION));
        out.push(t("    # Session behaviour.").fields(SESSION));
        out.extend(session.into_iter().map(|(key, s)| f(key, s)));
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
    let mut tracked_keys: Vec<String> = Vec::new();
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
            // Where no variant is for this computer the variants' steps all skip; the log
            // says so, or the deployment ends well having done nothing.
            let places: Vec<String> = p
                .variants
                .iter()
                .filter_map(|v| v.deploy_condition())
                .map(|c| format!("({c})"))
                .collect();
            if !places.is_empty() && places.len() == p.variants.len() {
                let t = |s: String| tagged("variants", s).fields(["variants".to_string()]);
                out.push(t(String::new()));
                out.push(t(format!("    if (-not ({}))", places.join(" -or "))));
                out.push(t("    {".into()));
                out.push(t("        Write-ADTLogEntry -Message 'No variant of this package is for this computer (architecture or Windows display language): its steps are skipped.' -Severity 2".into()));
                out.push(t("    }".into()));
            }
            out.extend(pre_behaviour(kind, &p.behaviour));
            // Before earlier versions go: a prerequisite that fails leaves them in place.
            // A repair puts back a runtime someone removed, too.
            if matches!(kind, DeploymentKind::Install | DeploymentKind::Repair) {
                let (lines, keys) = prerequisites(p);
                out.extend(lines);
                tracked_keys.extend(keys);
            }
            if kind == DeploymentKind::Install {
                let (lines, keys) = upgrade(&p.upgrade);
                out.extend(lines);
                tracked_keys.extend(keys);
            }
        }
        // After the machine uninstall succeeded: a failed one leaves every profile alone.
        if phase == Phase::Post && kind == DeploymentKind::Uninstall && p.per_user.is_active() {
            out.extend(per_user(crate::per_user::uninstall_lines(p)));
        }
        for (i, action) in p
            .actions(kind)
            .iter()
            .enumerate()
            .filter(|(_, a)| a.phase == phase)
        {
            let id = format!("{}[{i}]", kind.key());
            // The blank line moves with the step when its phase changes.
            out.push(line("").fields([id.clone(), format!("{id}.phase")]));
            let only = action
                .variant
                .as_deref()
                .and_then(|v| p.variant(v))
                .map(|v| (v.name.trim().to_string(), v.deploy_condition()));
            let rendered = render_action(&id, action, catalog, only);
            let runs = rendered.iter().any(|l| {
                l.text.contains("Start-ADT") || l.text.contains("Uninstall-ADTApplication")
            });
            // The line comes and goes with whatever in the step makes it run a process.
            let keys: Vec<String> = ["", ".phase", ".command", ".script"]
                .iter()
                .map(|k| format!("{id}{k}"))
                .collect();
            out.extend(rendered);
            if runs {
                // The toolkit keeps only the last process's exit code: a later success
                // would hide this step's request for a restart. 1641 outranks 3010.
                out.push(tagged("restart", format!("    {TRACK_RESTART}")).fields(keys.clone()));
                tracked_keys.extend(keys);
            }
        }
        if phase == Phase::Post && kind == DeploymentKind::Install {
            if p.per_user.is_active() {
                out.extend(per_user(crate::per_user::install_lines(p)));
            }
            out.extend(post_behaviour(&p.behaviour));
        }
        // A repair puts back the stub's folder and the entry; with the same version, users
        // who have the per-user part already do not get it again.
        if phase == Phase::Post && kind == DeploymentKind::Repair && p.per_user.is_active() {
            out.extend(per_user(crate::per_user::install_lines(p)));
        }
    }
    if !tracked_keys.is_empty() {
        tracked_keys.sort();
        tracked_keys.dedup();
        let t = |s: &str| tagged("restart", s).fields(tracked_keys.clone());
        out.push(t(""));
        out.push(t(
            "    ## A restart a step asked for. A failed step ends the deployment before this line;",
        ));
        out.push(t(
            "    ## a code set after the last process (by a script of its own) is kept.",
        ));
        out.push(t("    if ($restartExitCode -and (($adtSession.GetExitCode() -eq $stepExitCode) -or ($adtSession.AppRebootExitCodes -contains $adtSession.GetExitCode()))) { $adtSession.SetExitCode($restartExitCode) }"));
        // Set before any step reads it: the script runs in strict mode.
        let at = out
            .iter()
            .position(|l| l.text == "    )")
            .map_or(0, |i| i + 1);
        out.insert(at, t("    $restartExitCode = 0; $stepExitCode = 0"));
    }
    out.push(line("}"));
    out
}

/// After a process: keeps its request for a restart, which the next process's exit code
/// would otherwise replace. 1641 outranks 3010.
const TRACK_RESTART: &str = "$stepExitCode = $adtSession.GetExitCode(); if (($adtSession.AppRebootExitCodes -contains $stepExitCode) -and ($restartExitCode -ne 1641)) { $restartExitCode = $stepExitCode }";

/// After an `Uninstall-ADTApplication` that may run an EXE's uninstaller: the toolkit keeps
/// that one's exit code to itself (an MSI's it puts in the session), so a restart it asks
/// for is put there. 1641 outranks 3010.
const KEEP_EXE_RESTART: &str = " -PassThru | & { process { if (($adtSession.AppRebootExitCodes -contains $_.ExitCode) -and ($adtSession.GetExitCode() -ne 1641)) { $adtSession.SetExitCode($_.ExitCode) } } }";

/// Whether a step's removal needs [`KEEP_EXE_RESTART`]: not one of only MSI products, nor
/// one that says itself what becomes of the exit code.
fn removes_exe(action: &Action) -> bool {
    let param = |name: &str| {
        action
            .params
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v)
    };
    action
        .command
        .as_deref()
        .is_some_and(|c| c.eq_ignore_ascii_case("Uninstall-ADTApplication"))
        && ["ProductCode", "PassThru", "IgnoreExitCodes"]
            .iter()
            .all(|p| param(p).is_none())
        && !param("ApplicationType")
            .and_then(|v| v.as_str())
            .is_some_and(|t| t.eq_ignore_ascii_case("MSI"))
}

/// Installs each prerequisite where its detection rules do not find it, and checks that
/// they find it afterwards. Returns the lines and the fields of the processes they run,
/// for the restart lines.
fn prerequisites(p: &Project) -> (Vec<Line>, Vec<String>) {
    let mut out = Vec::new();
    let mut tracked = Vec::new();
    if p.prerequisites.is_empty() {
        return (out, tracked);
    }
    let head = |s: String| tagged("prerequisites", s).fields(["prerequisites"]);
    out.push(head(String::new()));
    out.push(head(
        "    ## Prerequisites: installed where they are missing, and never removed again.".into(),
    ));
    out.extend(
        crate::prereq::helper_lines()
            .iter()
            .map(|l| head(indent(l, 4))),
    );
    for (i, pr) in p.prerequisites.iter().enumerate() {
        let id = format!("prerequisites[{i}]");
        let key = |f: &str| format!("{id}.{f}");
        let name = if pr.name.trim().is_empty() {
            pr.file_name().to_string()
        } else {
            pr.name.trim().to_string()
        };
        let cond = pr.deploy_condition(p);
        // The condition indents every line inside it, so they all carry its fields.
        let wrap = [key("only_on"), key("variant")];
        let t = |s: String, fields: &[String]| {
            tagged(&id, s)
                .fields([id.clone()])
                .fields(fields.iter().cloned())
        };
        let inner = |s: String, fields: &[String]| {
            let at = if cond.is_some() { 8 } else { 4 };
            t(indent(&s, at), fields).fields(wrap.clone())
        };
        out.push(t(String::new(), &[]));
        out.push(t(
            format!("    ## {}", comment(&name)),
            &[key("name"), key("file")],
        ));
        if let Some(c) = &cond {
            out.push(t(format!("    if ({c})"), &wrap));
            out.push(t("    {".into(), &wrap));
        }
        for (l, fields) in crate::prereq::found_block(i, pr) {
            // One line each: a rule's script may be one piece with line breaks in it.
            let whole = inner(l, &fields);
            out.extend(whole.text.split('\n').map(|text| Line {
                text: text.to_string(),
                tag: whole.tag.clone(),
                fields: whole.fields.clone(),
            }));
        }
        let name_keys = [key("name"), key("file")];
        let run_keys = [key("file"), key("arguments"), key("success_exit_codes")];
        let mut call = if pr.is_msi() {
            format!(
                "Start-ADTMsiProcess -Action Install -FilePath {}",
                quote(pr.file.trim())
            )
        } else {
            format!("Start-ADTProcess -FilePath {}", quote(pr.file.trim()))
        };
        if let Some(a) = pr.arguments() {
            let param = if pr.is_msi() {
                "AdditionalArgumentList"
            } else {
                "ArgumentList"
            };
            call.push_str(&format!(" -{param} {}", quote(a)));
        }
        if !pr.success_exit_codes.is_empty() {
            let codes: Vec<String> = pr.success_exit_codes.iter().map(i32::to_string).collect();
            call.push_str(&format!(" -SuccessExitCodes {}", codes.join(", ")));
        }
        let said = |what: &str| quote(&format!("The prerequisite {name} {what}"));
        let none: &[String] = &[];
        let lines: Vec<(String, &[String])> = vec![
            ("if (& $prerequisiteFound)".into(), none),
            ("{".into(), none),
            (
                format!(
                    "    Write-ADTLogEntry -Message {}",
                    said("is there already; it is not installed again.")
                ),
                &name_keys[..],
            ),
            ("}".into(), none),
            ("else".into(), none),
            ("{".into(), none),
            (format!("    {call}"), &run_keys[..]),
            (format!("    {TRACK_RESTART}"), &run_keys[..]),
            (
                // A newer version there already (1638) is not this package's exit code.
                "    if ($adtSession.AppRebootExitCodes -notcontains $adtSession.GetExitCode()) { $adtSession.SetExitCode(0) }".into(),
                &run_keys[..],
            ),
            ("    if (-not (& $prerequisiteFound))".into(), none),
            ("    {".into(), none),
            // Files in use are replaced at the restart; the rules may find them only then.
            (
                "        if ($adtSession.AppRebootExitCodes -contains $stepExitCode)".into(),
                none,
            ),
            ("        {".into(), none),
            (
                format!(
                    "            Write-ADTLogEntry -Message {} -Severity 2",
                    said("was installed and needs a restart before its detection rules find it.")
                ),
                &name_keys[..],
            ),
            ("        }".into(), none),
            ("        else".into(), none),
            ("        {".into(), none),
            (
                format!(
                    "            throw {}",
                    said("was installed, but its detection rules do not find it.")
                ),
                &name_keys[..],
            ),
            ("        }".into(), none),
            ("    }".into(), none),
            ("}".into(), none),
        ];
        for (l, fields) in lines {
            out.push(inner(l, fields));
        }
        if cond.is_some() {
            out.push(t("    }".into(), &wrap));
        }
        tracked.extend([id.clone()]);
        tracked.extend(run_keys);
        tracked.extend(wrap);
    }
    (out, tracked)
}

/// The Active Setup lines of [`crate::per_user`], under a blank line.
fn per_user(lines: Vec<(String, Vec<String>)>) -> Vec<Line> {
    let mut out = vec![tagged("per_user", String::new()).fields(["per_user"])];
    out.extend(
        lines
            .into_iter()
            .map(|(l, keys)| tagged("per_user", indent(&l, 4)).fields(keys)),
    );
    out
}

/// Removes earlier versions, after the welcome dialog has closed the applications. Returns
/// the lines and the fields of the calls, for the restart lines.
fn upgrade(rules: &[UpgradeRule]) -> (Vec<Line>, Vec<String>) {
    let mut out = Vec::new();
    let mut tracked = Vec::new();
    for (i, rule) in rules.iter().enumerate() {
        let id = format!("upgrade[{i}]");
        let key = |field: &str| format!("{id}.{field}");
        // The comment is the description, or made from the fields when there is none.
        let (description, calls, comment_keys, call_keys) = match rule {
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
                if description.is_some() {
                    vec![key("description")]
                } else {
                    vec![key("description"), key("product_code")]
                },
                vec![key("product_code")],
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
                        if ty != ApplicationType::Msi {
                            call.push_str(KEEP_EXE_RESTART);
                        }
                        call
                    })
                    .collect();
                let what = match older_than {
                    Some(v) => format!("Remove versions of {name} older than {v}"),
                    None => format!("Remove installed versions of {name}"),
                };
                let comment_keys = if description.is_some() {
                    vec![key("description")]
                } else {
                    vec![key("description"), key("name"), key("older_than")]
                };
                let call_keys = [
                    "name",
                    "name_match",
                    "application_type",
                    "older_than",
                    "exe_arguments",
                ]
                .map(key)
                .to_vec();
                (
                    description.clone().unwrap_or(what),
                    calls,
                    comment_keys,
                    call_keys,
                )
            }
        };
        out.push(tagged(&id, String::new()).fields([id.clone()]));
        out.push(
            tagged(&id, format!("    ## {}", comment(&description)))
                .fields([id.clone()])
                .fields(comment_keys),
        );
        for c in calls {
            let call = tagged(&id, c)
                .fields([id.clone()])
                .fields(call_keys.iter().cloned());
            // A removal that asks for a restart: the installation after it would hide that.
            // The line is there with the rule, whatever its fields say.
            let track = tagged("restart", format!("    {TRACK_RESTART}")).fields([id.clone()]);
            tracked.push(id.clone());
            out.extend([call, track]);
        }
    }
    (out, tracked)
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
    // `keys` are the `behaviour.*` fields the line is written from.
    let t = |s: String, keys: &[&str]| {
        tagged("behaviour", s).fields(keys.iter().map(|k| format!("behaviour.{k}")))
    };
    let mut out = Vec::new();
    if kind == DeploymentKind::Install && b.block_on_pending_reboot {
        let keys = &["block_on_pending_reboot"];
        // Renamed files alone are left out: something nearly always has one pending.
        for line in [
            "",
            "    ## Wait for a pending restart: 1618 has Intune and Configuration Manager try again later.",
            "    $pendingReboot = Get-ADTPendingReboot",
            "    if ($pendingReboot.IsCBServicingRebootPending -or $pendingReboot.IsWindowsUpdateRebootPending -or $pendingReboot.IsSCCMClientRebootPending) {",
            "        Write-ADTLogEntry -Message 'Windows is waiting for a restart; the installation waits for it.' -Severity 2",
            "        Close-ADTSession -ExitCode 1618",
            "    }",
        ] {
            out.push(t(line.into(), keys));
        }
    }
    let has_procs = !b.processes_to_close.is_empty();
    let mut call = String::from("    Show-ADTInstallationWelcome");
    // What the whole block depends on, and what only the call does.
    let mut block: Vec<&str> = Vec::new();
    let mut keys: Vec<&str> = Vec::new();
    if has_procs {
        call.push_str(" -CloseProcesses $adtSession.AppProcessesToClose");
    }
    if kind == DeploymentKind::Install && b.show_welcome {
        block.push("show_welcome");
        keys.extend([
            "processes_to_close",
            "allow_defer",
            "persist_prompt",
            "check_disk_space",
            "minimize_windows",
            "custom_message",
        ]);
        if b.allow_defer {
            if b.defer_only_when_running && has_procs {
                call.push_str(" -AllowDeferCloseProcesses");
            } else {
                call.push_str(" -AllowDefer");
            }
            call.push_str(&format!(" -DeferTimes {}", b.defer_times));
            keys.extend([
                "defer_times",
                "defer_days",
                "defer_deadline",
                "defer_only_when_running",
                "defer_run_interval_minutes",
            ]);
            if let Some(days) = b.defer_days {
                call.push_str(&format!(" -DeferDays {days}"));
            }
            if let Some(deadline) = b.defer_deadline.as_deref().map(str::trim)
                && !deadline.is_empty()
            {
                call.push_str(&format!(" -DeferDeadline {}", quote(deadline)));
            }
            if let Some(m) = b.defer_run_interval_minutes {
                call.push_str(&format!(
                    " -DeferRunInterval ([System.TimeSpan]::FromMinutes({m}))"
                ));
            }
        }
        // Continuing needs deferral; without it the countdown closes the apps.
        let countdown = match b.countdown.unwrap_or_default() {
            WelcomeCountdown::Continue if !b.allow_defer => WelcomeCountdown::CloseApps,
            c => c,
        };
        if has_procs || countdown == WelcomeCountdown::Continue {
            call.push_str(&format!(" {} {}", countdown.parameter(), b.close_countdown));
            keys.push("close_countdown");
        }
        // Continuing writes a countdown even with no apps to close.
        keys.push("countdown");
        if has_procs {
            keys.extend(["block_execution", "prompt_to_save"]);
        }
        if b.check_disk_space {
            keys.push("required_disk_mb");
        }
        let disk = match b.required_disk_mb {
            Some(mb) if b.check_disk_space => format!(" -RequiredDiskSpace {mb}"),
            _ => String::new(),
        };
        for (on, flag) in [
            (b.persist_prompt, " -PersistPrompt"),
            (b.check_disk_space, " -CheckDiskSpace"),
            (!disk.is_empty(), disk.as_str()),
            (b.minimize_windows, " -MinimizeWindows"),
            (b.block_execution && has_procs, " -BlockExecution"),
            (b.prompt_to_save && has_procs, " -PromptToSave"),
            (
                b.custom_message.as_deref().is_some_and(|m| !m.is_empty()),
                " -CustomText",
            ),
        ] {
            if on {
                call.push_str(flag);
            }
        }
        keys.extend(block.iter().copied());
        out.push(t(String::new(), &block));
        out.push(t(
            "    ## Show the welcome dialog and close the applications that must not run.".into(),
            &block,
        ));
        out.push(t(call, &keys));
    } else if has_procs {
        block.push("processes_to_close");
        if kind == DeploymentKind::Install {
            block.push("show_welcome");
            call.push_str(" -Silent");
        } else {
            call.push_str(&format!(" -CloseProcessesCountdown {}", b.close_countdown));
            keys.push("close_countdown");
        }
        keys.extend(block.iter().copied());
        out.push(t(String::new(), &block));
        out.push(t(
            "    ## Close the applications that must not run.".into(),
            &block,
        ));
        out.push(t(call, &keys));
    }
    if b.show_progress {
        out.push(t(String::new(), &["show_progress"]));
        out.push(t(
            "    Show-ADTInstallationProgress".into(),
            &["show_progress"],
        ));
    }
    out
}

fn post_behaviour(b: &Behaviour) -> Vec<Line> {
    let t = |s: String, keys: &[&str]| {
        tagged("behaviour", s).fields(keys.iter().map(|k| format!("behaviour.{k}")))
    };
    let mut out = Vec::new();
    if b.show_completion {
        let message = b
            .completion_message
            .as_deref()
            .unwrap_or("The installation is complete.");
        out.push(t(String::new(), &["show_completion"]));
        out.push(t(
            format!(
                "    Show-ADTInstallationPrompt -Message {} -ButtonRightText 'OK' -NoWait",
                quote(message)
            ),
            &["show_completion", "completion_message"],
        ));
    }
    if b.restart_prompt {
        let mut call = String::from("    Show-ADTInstallationRestartPrompt");
        match b.restart_countdown {
            Some(s) => call.push_str(&format!(" -CountdownSeconds {s}")),
            None => call.push_str(" -NoCountdown"),
        }
        out.push(t(String::new(), &["restart_prompt"]));
        out.push(t(call, &["restart_prompt", "restart_countdown"]));
    }
    out
}

/// `variant` is the step's variant, by name, with where it applies (`None`: everywhere).
fn render_action(
    id: &str,
    action: &Action,
    catalog: &Catalog,
    variant: Option<(String, Option<String>)>,
) -> Vec<Line> {
    let key = |field: &str| format!("{id}.{field}");
    // Each line with the fields it is written from. Every wrapper, turned on or off,
    // indents every line inside it, so those lines carry the wrappers' keys as well.
    let inside = || [key("condition"), key("continue_on_error"), key("variant")];
    let mut body: Vec<(String, Vec<String>)> = match (&action.command, &action.script) {
        (Some(cmd), _) => {
            let params: Vec<_> = action
                .params
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            let keys = inside()
                .into_iter()
                .chain([key("command")])
                .chain(action.params.keys().map(|k| key(&format!("params.{k}"))))
                .collect();
            let mut call = invocation(catalog, cmd, &params);
            if removes_exe(action) {
                call.push_str(KEEP_EXE_RESTART);
            }
            vec![(call, keys)]
        }
        (None, Some(script)) => crate::detect::script_lines(script)
            .into_iter()
            .map(|l| {
                let mut keys = inside().to_vec();
                keys.push(key("script"));
                (l.trim_end().to_string(), keys)
            })
            .collect(),
        (None, None) => Vec::new(),
    };
    while body.last().is_some_and(|(l, _)| l.is_empty()) {
        body.pop();
    }
    let description = action.description.as_deref().unwrap_or("");
    let wrap = |body: Vec<(String, Vec<String>)>| {
        body.into_iter()
            .map(|(l, keys)| (indent(&l, 4), keys))
            .collect::<Vec<_>>()
    };

    // try/catch sits inside the condition: it is there or not by continue_on_error, and
    // the condition indents it.
    if action.continue_on_error {
        let k = || inside().to_vec();
        let mut wrapped = vec![("try".to_string(), k()), ("{".to_string(), k())];
        wrapped.extend(wrap(body));
        let mut log = k();
        log.push(key("description"));
        wrapped.extend([
            ("}".to_string(), k()),
            ("catch".to_string(), k()),
            ("{".to_string(), k()),
            (
                format!(
                    "    Write-ADTLogEntry -Message (\"{{0}} failed and was skipped: {{1}}\" -f {}, $_.Exception.Message) -Severity 2",
                    quote(if description.is_empty() { id } else { description })
                ),
                log,
            ),
            ("}".to_string(), k()),
        ]);
        body = wrapped;
    }
    // The outermost wrapper: only the condition decides these lines.
    if let Some(cond) = action.condition.as_deref().filter(|c| !c.trim().is_empty()) {
        let k = || vec![key("condition"), key("variant")];
        let mut wrapped = vec![(format!("if ({cond})"), k()), ("{".to_string(), k())];
        wrapped.extend(wrap(body));
        wrapped.push(("}".to_string(), k()));
        body = wrapped;
    }
    // Outside the condition: the variant decides whether the step is there at all.
    if let Some((name, Some(cond))) = &variant {
        let k = || vec![key("variant")];
        let mut wrapped = vec![
            (format!("if ({cond}) # {}", comment(name)), k()),
            ("{".to_string(), k()),
        ];
        wrapped.extend(wrap(body));
        wrapped.push(("}".to_string(), k()));
        body = wrapped;
    }

    let mut out = Vec::new();
    if !description.is_empty() {
        out.push(
            tagged(id, format!("    ## {}", comment(description))).fields([
                id.to_string(),
                key("description"),
                key("phase"),
            ]),
        );
    }
    for (l, keys) in body {
        let keys = [id.to_string(), key("enabled"), key("phase")]
            .into_iter()
            .chain(keys);
        if action.enabled {
            for text in indent(&l, 4).trim_end().split('\n') {
                out.push(tagged(id, text).fields(keys.clone()));
            }
        } else {
            // A value or condition can hold a line break; each line it makes is commented.
            let keys: Vec<String> = keys.collect();
            for c in comment_lines(&l, "    # [disabled] ") {
                out.push(tagged(id, c.trim_end().to_string()).fields(keys.clone()));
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

    #[test]
    fn prerequisites_install_where_missing_before_earlier_versions_go() {
        let mut p = Project::new(App::new("V", "App", "2.0"));
        p.install.push(
            Action::command(Phase::Main, "Start-ADTMsiProcess", "Install")
                .with("Action", "Install")
                .with("FilePath", "app.msi"),
        );
        p.upgrade.push(UpgradeRule::ProductCode {
            product_code: "{00000000-0000-0000-0000-000000000001}".into(),
            description: None,
        });
        p.prerequisites.push(crate::prereq::vc_redist());
        let mut msi = adtwrap_types::Prerequisite {
            name: "Runtime {2}".into(),
            file: r"Prereqs\runtime.msi".into(),
            arguments: Some("ALLUSERS=1".into()),
            variant: Some("x86".into()),
            success_exit_codes: vec![0],
            ..Default::default()
        };
        msi.detection = vec![adtwrap_types::DetectionRule::Script {
            script: "Test-Path 'C:\\Runtime'".into(),
        }];
        p.prerequisites.push(msi);
        p.variants.push(adtwrap_types::Variant {
            name: "x86".into(),
            arch: Some(adtwrap_types::VariantArch::X86),
            ..Default::default()
        });
        let out = render_project(&p);
        let text = &out.text;
        let install = text.find("function Install-ADTDeployment").unwrap();
        let uninstall = text.find("function Uninstall-ADTDeployment").unwrap();
        let repair = text.find("function Repair-ADTDeployment").unwrap();
        let exe = "Start-ADTProcess -FilePath 'Prereqs\\VC_redist.x64.exe' -ArgumentList '/install /quiet /norestart' -SuccessExitCodes 0, 1638";
        let msi = "Start-ADTMsiProcess -Action Install -FilePath 'Prereqs\\runtime.msi' -AdditionalArgumentList 'ALLUSERS=1' -SuccessExitCodes 0";
        let at = |s: &str| {
            text.match_indices(s)
                .map(|(i, _)| i)
                .collect::<Vec<usize>>()
        };
        // In Install and Repair, once each; never in Uninstall.
        for call in [exe, msi] {
            let found = at(call);
            assert_eq!(found.len(), 2, "{call}");
            assert!(found.iter().all(|i| *i < uninstall || *i > repair));
            assert!(found[0] > install && found[0] < uninstall);
        }
        // Before the earlier version is removed, after the restart variables are set.
        assert!(at(exe)[0] < at("Uninstall-ADTApplication -ProductCode")[0]);
        assert!(at("$restartExitCode = 0; $stepExitCode = 0")[0] < at(exe)[0]);
        assert!(text.contains("    if ($envOSArchitecture -eq 'X64')"));
        assert!(text.contains("    if ($envOSArchitecture -eq 'X86')"));
        assert!(text.contains(
            "'The prerequisite Runtime {2} was installed, but its detection rules do not find it.'"
        ));
        assert!(text.contains("            if (-not $found) { return $false }"));
        let spans: Vec<&str> = out.spans.iter().map(|s| s.id.as_str()).collect();
        assert!(spans.contains(&"prerequisites[0]") && spans.contains(&"prerequisites[1]"));
        // The rule's lines answer for its fields, and the call for the file.
        let lines: Vec<&str> = text.lines().collect();
        let keyed = |key: &str| -> Vec<&str> {
            out.fields
                .iter()
                .filter(|f| f.key == key)
                .flat_map(|f| lines[f.start - 1..f.end].iter().copied())
                .collect()
        };
        assert!(
            keyed("prerequisites[0].detection[0].data")
                .iter()
                .any(|l| l.contains("'14.44.35211.0'"))
        );
        assert!(
            keyed("prerequisites[1].file")
                .iter()
                .any(|l| l.contains(msi))
        );
        let Some(parsed) = crate::ps::parsed::parse(text) else {
            return;
        };
        assert_eq!(parsed.errors, Vec::<String>::new());
    }

    /// A package with something in every part the fields reach.
    fn rich() -> Project {
        let mut p = Project::new(App::new("Igor Pavlov", "7-Zip", "24.09"));
        p.app.author = Some("A. Selle".into());
        p.deployment.deploy_mode = DeployMode::Silent;
        p.behaviour.processes_to_close = vec![
            adtwrap_types::ProcessToClose::Name("7zFM".into()),
            adtwrap_types::ProcessToClose::Name("7zG".into()),
        ];
        p.behaviour.restart_prompt = true;
        p.behaviour.restart_countdown = Some(600);
        p.behaviour.show_completion = true;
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
        ];
        let mut pre = Action::command(Phase::Pre, "Uninstall-ADTApplication", "Remove EXE 7-Zip")
            .with("Name", "7-Zip")
            .with("ArgumentList", "/S");
        pre.continue_on_error = true;
        p.install.push(pre);
        p.install.push(
            Action::command(Phase::Main, "Start-ADTMsiProcess", "Install the MSI")
                .with("Action", "Install")
                .with("FilePath", "7z.msi"),
        );
        p.install.push(Action {
            description: Some("Associate archive types".into()),
            phase: Phase::Post,
            condition: Some("Test-Path -LiteralPath 'C:\\a.reg'".into()),
            script: Some("Start-ADTProcess -FilePath 'reg.exe'\nWrite-ADTLogEntry 'done'".into()),
            ..Action::default()
        });
        p.uninstall.push(
            Action::command(Phase::Main, "Start-ADTMsiProcess", "Uninstall")
                .with("Action", "Uninstall")
                .with("ProductCode", "{23170F69-40C1-2702-2409-000001000000}"),
        );
        // Both wrappers around a script.
        p.repair.push(Action {
            description: Some("Repair the association".into()),
            phase: Phase::Main,
            condition: Some("Test-Path 'r.reg'".into()),
            continue_on_error: true,
            script: Some("Start-ADTProcess -FilePath 'reg.exe'".into()),
            ..Action::default()
        });
        p
    }

    /// A here-string's closing mark must start its line, and its text is not indented:
    /// such a step keeps its lines as they were written, one line of the script each.
    #[test]
    fn a_here_string_in_a_step_is_left_alone() {
        let action = Action {
            condition: Some("$true".into()),
            continue_on_error: true,
            script: Some("$t = @'\n  one\n'@\nUse-It $t".into()),
            ..Action::default()
        };
        let lines = render_action(
            "install[0]",
            &action,
            adtwrap_catalog::get_or_latest(""),
            None,
        );
        let text: Vec<&str> = lines.iter().map(|l| l.text.as_str()).collect();
        assert!(text.iter().all(|l| !l.contains('\n')), "{text:?}");
        let at = text.iter().position(|l| l.ends_with("$t = @'")).unwrap();
        assert_eq!(&text[at + 1..at + 4], ["  one", "'@", "Use-It $t"]);
    }

    /// [`rich`] with a registry value and a file for each user.
    fn with_per_user() -> Project {
        let mut p = rich();
        p.per_user.registry.push(adtwrap_types::PerUserValue {
            key: r"Software\7-Zip\FM".into(),
            name: "ShowDots".into(),
            kind: adtwrap_types::RegistryType::DWord,
            value: Some(1.into()),
            ..Default::default()
        });
        p.per_user.files.push(adtwrap_types::PerUserFile {
            source: "7zFM.ini".into(),
            ..Default::default()
        });
        p
    }

    #[test]
    fn per_user_settings_go_through_active_setup() {
        let out = render_project(&with_per_user());
        let lines: Vec<&str> = out.text.lines().collect();
        let at = |text: &str| {
            lines
                .iter()
                .position(|l| l.trim() == text)
                .unwrap_or_else(|| panic!("{text}\n{}", out.text))
        };
        let call = r#"Set-ADTActiveSetup -StubExePath $adtPowerShell -Arguments "-ExecutionPolicy Bypass -NoProfile -NoLogo -WindowStyle Hidden -File `"$adtPerUser\PerUser-Igor_Pavlov_7-Zip.ps1`" -Mode Install" -Key 'Igor_Pavlov_7-Zip' -Description '7-Zip' -Version '24,9,0,1'"#;
        let register = at(call);
        let post = at("## MARK: Post-Install");
        let pre_uninstall = at("## MARK: Pre-Uninstall");
        assert!(post < register && register < pre_uninstall);
        // A repair registers it again, after the repair itself.
        let again = lines.iter().rposition(|l| l.trim() == call).unwrap();
        assert!(at("## MARK: Post-Repair") < again, "{}", out.text);
        let purge = at("Set-ADTActiveSetup -Key 'Igor_Pavlov_7-Zip' -PurgeActiveSetupKey");
        let cleanup = lines
            .iter()
            .position(|l| {
                l.contains("-Key 'Igor_Pavlov_7-Zip_Cleanup'") && l.contains("-Mode Cleanup")
            })
            .unwrap();
        // After the machine uninstall, so a failed one leaves the profiles alone.
        let post_uninstall = at("## MARK: Post-Uninstallation");
        assert!(pre_uninstall < at("## MARK: Uninstall"));
        assert!(post_uninstall < purge && purge < cleanup && cleanup < at("## MARK: Pre-Repair"));
        assert!(out.spans.iter().any(|s| s.id == "per_user"));
        // Without anything for each user, nothing of it is written.
        let plain = render_project(&rich());
        assert!(!plain.text.contains("ActiveSetup"));
        let Some(parsed) = crate::ps::parsed::parse(&out.text) else {
            return;
        };
        assert_eq!(parsed.errors, Vec::<String>::new());
    }

    /// The lines of every span of `key`, one list per span.
    fn spans_of(out: &Script, key: &str) -> Vec<Vec<String>> {
        let lines: Vec<&str> = out.text.lines().collect();
        out.fields
            .iter()
            .filter(|f| f.key == key)
            .map(|f| {
                lines[f.start - 1..f.end]
                    .iter()
                    .map(|l| l.to_string())
                    .collect()
            })
            .collect()
    }

    #[test]
    fn a_step_of_a_variant_runs_only_where_it_applies() {
        let mut p = rich();
        p.variants.push(adtwrap_types::Variant {
            name: "Swedish x86".into(),
            arch: Some(adtwrap_types::VariantArch::X86),
            language: Some("sv".into()),
            ..Default::default()
        });
        p.install[1].variant = Some("swedish X86".into());
        p.install[1].condition = Some("Test-Path 'a'".into());
        let out = render_project(&p);
        let text = &out.text;
        let at = text
            .find(
                "if ($envOSArchitecture -eq 'X86' -and $currentUILanguage -eq 'SV') # Swedish x86",
            )
            .unwrap_or_else(|| panic!("{text}"));
        // Where no variant applies, the log says why nothing ran.
        assert!(
            text.contains(
                "if (-not (($envOSArchitecture -eq 'X86' -and $currentUILanguage -eq 'SV')))"
            ),
            "{text}"
        );
        assert!(text.contains("No variant of this package is for this computer"));
        // The step's own condition sits inside.
        assert!(text[at..].find("if (Test-Path 'a')").is_some());
        if let Some(parsed) = crate::ps::parsed::parse(text) {
            assert_eq!(parsed.errors, Vec::<String>::new());
        }
    }

    #[test]
    fn welcome_deadline_countdown_and_disk_space() {
        let welcome = |p: &Project| {
            render_project(p)
                .text
                .lines()
                .find(|l| l.contains("Show-ADTInstallationWelcome"))
                .unwrap()
                .to_string()
        };
        let mut p = rich();
        p.behaviour.defer_days = Some(7);
        p.behaviour.defer_deadline = Some("2026-12-31T18:00".into());
        p.behaviour.defer_only_when_running = true;
        p.behaviour.defer_run_interval_minutes = Some(30);
        p.behaviour.countdown = Some(WelcomeCountdown::CloseAppsAlways);
        p.behaviour.prompt_to_save = true;
        p.behaviour.required_disk_mb = Some(500);
        let line = welcome(&p);
        for part in [
            "-AllowDeferCloseProcesses -DeferTimes 3 -DeferDays 7 -DeferDeadline '2026-12-31T18:00'",
            "-DeferRunInterval ([System.TimeSpan]::FromMinutes(30))",
            "-ForceCloseProcessesCountdown 60",
            "-CheckDiskSpace -RequiredDiskSpace 500",
            "-PromptToSave",
        ] {
            assert!(line.contains(part), "{part}: {line}");
        }
        assert!(!line.contains(" -AllowDefer "), "{line}");
        // Continuing needs no apps to close; the disk space needs the check.
        p.behaviour.processes_to_close.clear();
        p.behaviour.countdown = Some(WelcomeCountdown::Continue);
        p.behaviour.check_disk_space = false;
        let line = welcome(&p);
        assert!(line.contains("-AllowDefer -DeferTimes 3"), "{line}");
        assert!(line.contains("-ForceCountdown 60"), "{line}");
        assert!(
            !line.contains("RequiredDiskSpace") && !line.contains("PromptToSave"),
            "{line}"
        );
    }

    #[test]
    fn a_pending_restart_stops_only_the_install() {
        let mut p = rich();
        assert!(!render_project(&p).text.contains("Get-ADTPendingReboot"));
        p.behaviour.block_on_pending_reboot = true;
        let text = render_project(&p).text;
        assert_eq!(text.matches("Get-ADTPendingReboot").count(), 1, "{text}");
        let check = text.find("Get-ADTPendingReboot").unwrap();
        let install = text.find("function Install-ADTDeployment").unwrap();
        let uninstall = text.find("function Uninstall-ADTDeployment").unwrap();
        assert!(install < check && check < uninstall);
        assert!(text.contains("Close-ADTSession -ExitCode 1618"));
    }

    /// So does one from the removal of an earlier version.
    #[test]
    fn a_restart_an_upgrade_asks_for_is_kept() {
        let text = render_project(&rich()).text;
        let lines: Vec<&str> = text.lines().collect();
        let calls: Vec<usize> = (0..lines.len())
            .filter(|i| lines[*i].starts_with("    Uninstall-ADTApplication"))
            .collect();
        assert!(calls.len() > 1, "{text}");
        for i in calls {
            assert_eq!(lines[i + 1].trim(), TRACK_RESTART);
            // The toolkit itself keeps the exit code of an MSI only.
            let msi = lines[i].contains("-ProductCode") || lines[i].contains("'MSI'");
            assert_eq!(lines[i].ends_with(KEEP_EXE_RESTART), !msi, "{}", lines[i]);
        }
    }

    #[test]
    fn a_restart_request_survives_later_steps() {
        let text = render_project(&rich()).text;
        let install = &text[text.find("function Install-ADTDeployment").unwrap()..];
        let install = &install[..install.find("\n}").unwrap()];
        // Set before the first read: the script runs in strict mode.
        let set = install.find("$restartExitCode = 0").unwrap();
        assert!(
            set < install.find("MARK: Pre-Install").unwrap(),
            "{install}"
        );
        assert!(
            install.contains("$stepExitCode = $adtSession.GetExitCode(); if (($adtSession.AppRebootExitCodes -contains $stepExitCode)"),
            "{install}"
        );
        // A later step's own success code (pnputil's 259) does not hide the restart; a code
        // a script set after the last process does.
        assert!(
            install.contains("($adtSession.GetExitCode() -eq $stepExitCode)"),
            "{install}"
        );
        assert!(
            install
                .trim_end()
                .ends_with("$adtSession.SetExitCode($restartExitCode) }"),
            "{install}"
        );
    }

    #[test]
    fn a_field_names_the_lines_it_writes() {
        let out = render_project(&rich());
        let one = |key: &str| {
            let s = spans_of(&out, key);
            assert_eq!(s.len(), 1, "{key}: {s:#?}");
            s.into_iter().next().unwrap()
        };
        let only = |key: &str, text: &str| {
            let s = one(key);
            assert!(s.len() == 1 && s[0].contains(text), "{key}: {s:#?}");
        };
        only(
            "deployment.deploy_mode",
            "[System.String]$DeployMode = 'Silent',",
        );
        only(
            "deployment.suppress_reboot_exit_code",
            "$SuppressRebootPassThru,",
        );
        only("app.vendor", "AppVendor = 'Igor Pavlov'");
        only("app.author", "AppScriptAuthor = 'A. Selle'");
        only("deployment.require_admin", "RequireAdmin = $true");
        only("behaviour.processes_to_close[1]", "AppProcessesToClose");
        // Deferral is only offered on install.
        only("behaviour.allow_defer", "Show-ADTInstallationWelcome");
        only("behaviour.allow_defer", "-AllowDefer -DeferTimes 3");
        only("behaviour.restart_countdown", "-CountdownSeconds 600");
        only(
            "install[1].params.FilePath",
            "Start-ADTMsiProcess -Action 'Install' -FilePath '7z.msi'",
        );
        only("install[1].description", "## Install the MSI");
        let older = one("upgrade[1].older_than");
        assert!(older.len() == 2 && older[1].contains("-lt [System.Version]'24.09.0.0'"));
        assert_eq!(
            one("install[2].condition")[0],
            "    if (Test-Path -LiteralPath 'C:\\a.reg')"
        );
        // The rule's own lines, between the two places that keep a restart it asks for.
        let rule = spans_of(&out, "upgrade[0]");
        assert_eq!(rule.len(), 3, "{rule:#?}");
        assert_eq!(rule[1].len(), 4, "{rule:#?}");
        assert!(rule[1][2].contains("Uninstall-ADTApplication"));
        assert_eq!(one("upgrade[0].description"), ["    ## Remove 7-Zip 23.01"]);
        // The comment of a rule without a description is made from its name.
        assert_eq!(one("upgrade[1].name").len(), 2);

        // Progress and closing apps are in all three functions.
        let progress = spans_of(&out, "behaviour.show_progress");
        assert_eq!(progress.len(), 3, "{progress:#?}");
        assert!(
            progress
                .iter()
                .all(|s| s.last().unwrap() == "    Show-ADTInstallationProgress")
        );
        let countdown = spans_of(&out, "behaviour.close_countdown");
        assert_eq!(countdown.len(), 3, "{countdown:#?}");
        assert!(
            countdown
                .iter()
                .all(|s| s.len() == 1 && s[0].contains("-CloseProcessesCountdown 60"))
        );
        // The list itself: the session line and the three welcome blocks.
        assert_eq!(spans_of(&out, "behaviour.processes_to_close").len(), 4);

        // Each wrapper line carries only the keys that change it: the condition's own
        // lines do not move with continue on error, the try/catch lines move with both.
        let lines: Vec<&str> = out.text.lines().collect();
        let line_of = |text: &str| lines.iter().position(|l| l.trim() == text).unwrap() + 1;
        let in_spans = |key: &str, n: usize| {
            out.fields
                .iter()
                .any(|f| f.key == key && (f.start..=f.end).contains(&n))
        };
        let cond = line_of("if (Test-Path 'r.reg')");
        // Under the `if` come its `{` and then the `try`.
        let tr = cond + 2;
        assert_eq!(lines[tr - 1].trim(), "try");
        assert!(in_spans("repair[0].condition", cond));
        assert!(!in_spans("repair[0].continue_on_error", cond));
        assert!(in_spans("repair[0].condition", tr) && in_spans("repair[0].continue_on_error", tr));
        assert!(!in_spans("repair[0].script", tr));

        let mut p = rich();
        p.deployment.oobe_detection = false;
        let out = render_project(&p);
        let s = spans_of(&out, "deployment.oobe_detection");
        assert_eq!(s.len(), 1);
        assert_eq!(
            s[0],
            [
                "",
                "    # Session behaviour.",
                "    NoOobeDetection = $true"
            ]
        );
    }

    use crate::tagged::changed_lines as changed;

    /// A change to one field of a package.
    type Edit = fn(&mut Project);

    fn upgrade_name(p: &mut Project, f: impl FnOnce(&mut UpgradeRule)) {
        f(&mut p.upgrade[1]);
    }

    #[test]
    fn every_line_an_edit_changes_is_in_its_field() {
        let edits: &[(&str, Edit)] = &[
            ("app.vendor", |p| p.app.vendor = "Pavlov".into()),
            ("app.name", |p| p.app.name = "7z".into()),
            ("app.version", |p| p.app.version = "25.0".into()),
            ("app.arch", |p| p.app.arch = adtwrap_types::Arch::Arm64),
            ("app.lang", |p| p.app.lang = "SV".into()),
            ("app.revision", |p| p.app.revision = "02".into()),
            ("app.author", |p| p.app.author = None),
            ("app.script_version", |p| {
                p.app.script_version = "2.0.0".into()
            }),
            ("deployment.deploy_mode", |p| {
                p.deployment.deploy_mode = DeployMode::Auto
            }),
            ("deployment.require_admin", |p| {
                p.deployment.require_admin = !p.deployment.require_admin
            }),
            ("deployment.suppress_reboot_exit_code", |p| {
                p.deployment.suppress_reboot_exit_code = !p.deployment.suppress_reboot_exit_code
            }),
            ("deployment.terminal_server_mode", |p| {
                p.deployment.terminal_server_mode = !p.deployment.terminal_server_mode
            }),
            ("deployment.oobe_detection", |p| {
                p.deployment.oobe_detection = !p.deployment.oobe_detection
            }),
            ("deployment.session_detection", |p| {
                p.deployment.session_detection = !p.deployment.session_detection
            }),
            ("deployment.mount_wim", |p| {
                p.deployment.mount_wim = !p.deployment.mount_wim
            }),
            ("deployment.success_exit_codes", |p| {
                p.deployment.success_exit_codes = vec![0, 1707]
            }),
            ("deployment.reboot_exit_codes", |p| {
                p.deployment.reboot_exit_codes = vec![3010]
            }),
            ("deployment.install_name", |p| {
                p.deployment.install_name = Some("7-Zip".into())
            }),
            ("deployment.install_title", |p| {
                p.deployment.install_title = Some("7-Zip 24".into())
            }),
            ("behaviour.processes_to_close", |p| {
                p.behaviour.processes_to_close.clear()
            }),
            ("behaviour.processes_to_close[0]", |p| {
                if let Some(x) = p.behaviour.processes_to_close.get_mut(0) {
                    *x = adtwrap_types::ProcessToClose::Name("7z".into());
                }
            }),
            ("behaviour.show_welcome", |p| {
                p.behaviour.show_welcome = !p.behaviour.show_welcome
            }),
            ("behaviour.allow_defer", |p| {
                p.behaviour.allow_defer = !p.behaviour.allow_defer
            }),
            ("behaviour.defer_times", |p| p.behaviour.defer_times = 5),
            ("behaviour.defer_days", |p| p.behaviour.defer_days = Some(7)),
            ("behaviour.defer_deadline", |p| {
                p.behaviour.defer_deadline = Some("2026-12-31".into())
            }),
            ("behaviour.defer_only_when_running", |p| {
                p.behaviour.defer_only_when_running = true
            }),
            ("behaviour.defer_run_interval_minutes", |p| {
                p.behaviour.defer_run_interval_minutes = Some(30)
            }),
            ("behaviour.countdown", |p| {
                p.behaviour.countdown = Some(WelcomeCountdown::Continue)
            }),
            ("behaviour.prompt_to_save", |p| {
                p.behaviour.prompt_to_save = true
            }),
            ("behaviour.required_disk_mb", |p| {
                p.behaviour.required_disk_mb = Some(500)
            }),
            ("behaviour.close_countdown", |p| {
                p.behaviour.close_countdown = 120
            }),
            ("behaviour.persist_prompt", |p| {
                p.behaviour.persist_prompt = !p.behaviour.persist_prompt
            }),
            ("behaviour.check_disk_space", |p| {
                p.behaviour.check_disk_space = !p.behaviour.check_disk_space
            }),
            ("behaviour.minimize_windows", |p| {
                p.behaviour.minimize_windows = !p.behaviour.minimize_windows
            }),
            ("behaviour.block_execution", |p| {
                p.behaviour.block_execution = !p.behaviour.block_execution
            }),
            ("behaviour.custom_message", |p| {
                p.behaviour.custom_message = Some("Save first".into())
            }),
            ("behaviour.show_progress", |p| {
                p.behaviour.show_progress = !p.behaviour.show_progress
            }),
            ("behaviour.show_completion", |p| {
                p.behaviour.show_completion = !p.behaviour.show_completion
            }),
            ("behaviour.completion_message", |p| {
                p.behaviour.completion_message = Some("Done".into())
            }),
            ("behaviour.restart_prompt", |p| {
                p.behaviour.restart_prompt = !p.behaviour.restart_prompt
            }),
            ("behaviour.restart_countdown", |p| {
                p.behaviour.restart_countdown = None
            }),
            ("install[0].continue_on_error", |p| {
                p.install[0].continue_on_error = !p.install[0].continue_on_error
            }),
            ("install[0].description", |p| {
                p.install[0].description = Some("Remove it".into())
            }),
            ("install[0].params.Name", |p| {
                p.install[0].params.insert("Name".into(), "7-Zip*".into());
            }),
            ("install[1].command", |p| {
                p.install[1].command = Some("Start-ADTProcess".into())
            }),
            ("install[1].params.FilePath", |p| {
                p.install[1]
                    .params
                    .insert("FilePath".into(), "7z2409.msi".into());
            }),
            ("install[1].description", |p| {
                p.install[1].description = None
            }),
            ("install[1].condition", |p| {
                p.install[1].condition = Some("$true".into())
            }),
            ("install[1].variant", |p| {
                p.install[1].variant = Some("x64".into())
            }),
            ("install[1].enabled", |p| {
                p.install[1].enabled = !p.install[1].enabled
            }),
            ("install[1].phase", |p| p.install[1].phase = Phase::Post),
            ("install[2].condition", |p| {
                p.install[2].condition = Some("Test-Path 'b'".into())
            }),
            ("install[2].script", |p| {
                p.install[2].script = Some("Write-ADTLogEntry 'x'".into())
            }),
            ("uninstall[0].params.ProductCode", |p| {
                p.uninstall[0]
                    .params
                    .insert("ProductCode".into(), "{0}".into());
            }),
            ("uninstall[0].condition", |p| {
                p.uninstall[0].condition = Some("Test-Path 'c'".into())
            }),
            ("uninstall[0].continue_on_error", |p| {
                p.uninstall[0].continue_on_error = !p.uninstall[0].continue_on_error
            }),
            ("repair[0].condition", |p| p.repair[0].condition = None),
            ("repair[0].continue_on_error", |p| {
                p.repair[0].continue_on_error = !p.repair[0].continue_on_error
            }),
            ("repair[0].script", |p| {
                p.repair[0].script = Some(
                    "Start-ADTProcess -FilePath 'x.exe'
exit 0"
                        .into(),
                )
            }),
            ("repair[0].description", |p| p.repair[0].description = None),
            ("upgrade[0].product_code", |p| {
                if let UpgradeRule::ProductCode { product_code, .. } = &mut p.upgrade[0] {
                    *product_code = "{1}".into();
                }
            }),
            ("upgrade[0].description", |p| {
                if let UpgradeRule::ProductCode { description, .. } = &mut p.upgrade[0] {
                    *description = None;
                }
            }),
            ("upgrade[1].name", |p| {
                upgrade_name(p, |r| {
                    if let UpgradeRule::Name { name, .. } = r {
                        *name = "7z".into();
                    }
                })
            }),
            ("upgrade[1].name_match", |p| {
                upgrade_name(p, |r| {
                    if let UpgradeRule::Name { name_match, .. } = r {
                        *name_match = NameMatch::Exact;
                    }
                })
            }),
            ("upgrade[1].application_type", |p| {
                upgrade_name(p, |r| {
                    if let UpgradeRule::Name {
                        application_type, ..
                    } = r
                    {
                        *application_type = ApplicationType::All;
                    }
                })
            }),
            ("upgrade[1].older_than", |p| {
                upgrade_name(p, |r| {
                    if let UpgradeRule::Name { older_than, .. } = r {
                        *older_than = None;
                    }
                })
            }),
            ("upgrade[1].exe_arguments", |p| {
                upgrade_name(p, |r| {
                    if let UpgradeRule::Name {
                        application_type,
                        exe_arguments,
                        ..
                    } = r
                    {
                        *application_type = ApplicationType::Exe;
                        *exe_arguments = Some("/S".into());
                    }
                })
            }),
            ("upgrade[1].description", |p| {
                upgrade_name(p, |r| {
                    if let UpgradeRule::Name { description, .. } = r {
                        *description = Some("Old ones".into());
                    }
                })
            }),
            ("per_user", |p| p.per_user = Default::default()),
            ("per_user.key", |p| p.per_user.key = "Contoso".into()),
            ("per_user.cleanup_on_uninstall", |p| {
                p.per_user.cleanup_on_uninstall = !p.per_user.cleanup_on_uninstall
            }),
            ("per_user.files", |p| p.per_user.files.clear()),
            ("per_user.installer", |p| {
                if p.per_user.is_active() {
                    p.per_user.installer = Some(adtwrap_types::PerUserInstaller {
                        file: "UserSetup.exe".into(),
                        ..Default::default()
                    });
                }
            }),
        ];
        // The same edits over packages that take other branches of the generator.
        let mut bases = vec![rich()];
        let mut p = rich();
        p.behaviour.show_welcome = false;
        bases.push(p);
        let mut p = rich();
        p.behaviour.processes_to_close.clear();
        bases.push(p);
        let mut p = rich();
        p.behaviour.defer_days = Some(7);
        bases.push(p);
        let mut p = rich();
        p.variants.push(adtwrap_types::Variant {
            name: "x64".into(),
            arch: Some(adtwrap_types::VariantArch::X64),
            ..Default::default()
        });
        bases.push(p);
        let mut p = rich();
        p.uninstall[0].condition = Some("Test-Path 'u'".into());
        p.uninstall[0].continue_on_error = true;
        bases.push(p);
        bases.push(with_per_user());

        let mut changes = vec![false; edits.len()];
        for base in &bases {
            check_edits(base, edits, &mut changes);
        }
        for ((key, _), changed) in edits.iter().zip(changes) {
            assert!(changed, "{key} changes nothing in any package");
        }

        // A parameter removed has no line left: no span names it, and the window marks
        // the diff instead.
        let base = rich();
        let mut p = base.clone();
        p.install[1].params.shift_remove("FilePath");
        let (old, new) = (render_project(&base), render_project(&p));
        assert!(!changed(&old.text, &new.text).is_empty());
        assert!(
            new.fields
                .iter()
                .all(|f| f.key != "install[1].params.FilePath")
        );
    }

    /// Every changed line of every edit of `base` is in a span of the edit's key; marks
    /// in `changes` the edits that change anything.
    fn check_edits(base: &Project, edits: &[(&str, Edit)], changes: &mut [bool]) {
        let before = render_project(base);
        for ((key, edit), changes) in edits.iter().zip(changes.iter_mut()) {
            let mut p = base.clone();
            edit(&mut p);
            let after = render_project(&p);
            *changes |= before.text != after.text;
            // Both ways: the edit, and undoing it.
            for (old, new) in [(&before, &after), (&after, &before)] {
                let text: Vec<&str> = new.text.lines().collect();
                for n in changed(&old.text, &new.text) {
                    // A blank line can match either side of an insertion.
                    if text[n - 1].trim().is_empty() {
                        continue;
                    }
                    assert!(
                        new.fields
                            .iter()
                            .any(|f| f.key == *key && (f.start..=f.end).contains(&n)),
                        "{key}: line {n} `{}` is not in its spans {:?}",
                        text[n - 1],
                        new.fields
                            .iter()
                            .filter(|f| f.key == *key)
                            .collect::<Vec<_>>()
                    );
                }
            }
        }
    }
}
