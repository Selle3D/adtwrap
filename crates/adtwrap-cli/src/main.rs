//! adtwrap.exe, the command line over adtwrap-app.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use adtwrap_app::{BuildOptions, Env, NewRequest, SessionStep};
use adtwrap_catalog::CatalogExt;
use adtwrap_types::footprint::{Footprint, Verdict};
use adtwrap_types::{Arch, Severity};
use adtwrap_workspace::settings::PsadtSource;
use adtwrap_workspace::{Company, Settings};
use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand, ValueEnum};

// What this prints holds text from installers, file names, sandbox runs and records written
// by earlier runs. These shadow the std macros for the whole file, so none of it can reach
// the terminal with an escape sequence in it.
macro_rules! println {
    ($($t:tt)*) => { ::std::println!("{}", terminal_safe(&format!($($t)*))) };
}
macro_rules! eprintln {
    ($($t:tt)*) => { ::std::eprintln!("{}", terminal_safe(&format!($($t)*))) };
}

/// `s` with control characters (C0 but newline and tab, DEL, C1) shown as `\u{…}` escapes,
/// so a terminal shows them instead of acting on them.
fn terminal_safe(s: &str) -> std::borrow::Cow<'_, str> {
    let unsafe_char = |c: char| c.is_control() && c != '\n' && c != '\t';
    if !s.chars().any(unsafe_char) {
        return s.into();
    }
    s.chars()
        .map(|c| {
            if unsafe_char(c) {
                c.escape_unicode().to_string()
            } else {
                c.to_string()
            }
        })
        .collect::<String>()
        .into()
}

#[derive(Parser)]
#[command(
    name = "adtwrap",
    version,
    about = "Wrap MSI, MSIX and EXE installers in PSAppDeployToolkit v4 packages"
)]
struct Cli {
    /// Folder holding settings.toml (default: %APPDATA%\adtwrap).
    #[arg(long, global = true, value_name = "DIR")]
    settings: Option<PathBuf>,

    /// Company to work in (default: the one holding the project, else the active one).
    #[arg(long, short = 'c', global = true)]
    company: Option<String>,

    /// Memory for Windows Sandbox in MB, instead of the one in settings (default 8192).
    #[arg(long, global = true, value_name = "MB")]
    sandbox_memory: Option<u32>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Manage companies.
    #[command(subcommand)]
    Company(CompanyCmd),
    /// Create a package from an installer and/or typed values.
    New {
        /// MSI, MSIX or EXE to read and copy into Files.
        #[arg(long, value_name = "FILE", conflicts_with = "winget")]
        from: Option<PathBuf>,
        /// A WinGet package id, such as 7zip.7zip: winget downloads its installer (checking
        /// its SHA-256) and the manifest gives the publisher, name, version and silent
        /// switches. --app-version picks its version; else the newest.
        #[arg(long, value_name = "ID")]
        winget: Option<String>,
        /// With --winget: the installer type to take, such as msi, exe or nullsoft. Without
        /// it an MSI is always taken when the package has one, else what winget picks.
        #[arg(long, value_name = "TYPE", requires = "winget")]
        installer_type: Option<String>,
        #[arg(long)]
        vendor: Option<String>,
        #[arg(long)]
        name: Option<String>,
        #[arg(long = "app-version")]
        app_version: Option<String>,
        #[arg(long, value_enum)]
        arch: Option<ArchArg>,
        #[arg(long)]
        lang: Option<String>,
        #[arg(long)]
        template: Option<String>,
    },
    /// Read an installer into an existing project (comments in adtwrap.toml are not kept).
    Import {
        installer: PathBuf,
        #[arg(default_value = ".")]
        project: PathBuf,
        /// Add it as a variant of its own: another architecture or language of the app.
        #[arg(long)]
        variant: bool,
    },
    /// Check a project; exits non-zero on errors (or warnings with --strict).
    Validate {
        #[arg(default_value = ".")]
        project: PathBuf,
        #[arg(long)]
        strict: bool,
    },
    /// Who may approve builds where the company requires an approval, and the certificates
    /// they sign with.
    #[command(subcommand)]
    Reviewer(ReviewerCmd),
    /// Approve the current build of a package, or with --status show who approved it.
    /// A new build needs a new approval; where the company requires approval, publishing
    /// waits for one by someone other than the packager who built it, and compares the build
    /// with the project before signing it.
    Approve {
        #[arg(default_value = ".")]
        project: PathBuf,
        /// What was reviewed, kept with the approval.
        #[arg(long, default_value = "")]
        note: String,
        /// Only show the build and where its approval stands.
        #[arg(long)]
        status: bool,
        /// The build that was reviewed, as --status shows it (SHA-256). Another one is not
        /// approved. Needed where the company requires approvals.
        #[arg(long, value_name = "SHA256")]
        build: Option<String>,
    },
    /// Build Release\ for a project.
    Build {
        #[arg(default_value = ".")]
        project: PathBuf,
        #[arg(long, value_name = "VERSION")]
        psadt_version: Option<String>,
        #[arg(long, value_enum)]
        source: Option<SourceArg>,
        /// Line for the changelog.
        #[arg(long)]
        note: Option<String>,
    },
    /// Run the built package and record the result: on this machine (it installs here)
    /// or in a fresh Windows Sandbox.
    Test {
        #[arg(default_value = ".")]
        project: PathBuf,
        #[arg(long, value_enum, default_value = "sandbox")]
        place: PlaceArg,
        /// Deployment types in order, e.g. install,uninstall.
        #[arg(long, value_delimiter = ',', default_value = "install,uninstall")]
        steps: Vec<String>,
        #[arg(long, default_value = "Silent")]
        mode: String,
        /// Sandbox only: allow network access.
        #[arg(long)]
        network: bool,
        /// Sandbox only: leave it open after the run.
        #[arg(long)]
        keep_open: bool,
        /// Sandbox only: install this earlier built version first, to see this one replace it.
        #[arg(long, value_name = "VERSION")]
        previous: Option<String>,
        /// Sandbox only: do not record what the steps change (faster; leftovers are not
        /// checked).
        #[arg(long)]
        no_footprint: bool,
        /// Sandbox only: scenarios to check as well, e.g. --check reinstall,launch.
        #[arg(long, value_enum, value_delimiter = ',')]
        check: Vec<CheckArg>,
        /// Sandbox only: use what the install showed: its uninstall entry as the detection
        /// rule in place of the proposal's placeholder, its name for the uninstall, and the programs
        /// it added as the processes to close when the package names none.
        #[arg(long)]
        apply_findings: bool,
        /// Sandbox only: leave the package's prerequisites to the package, to see it
        /// install them (an uninstall then counts them as left behind). By default they
        /// are installed before the first step.
        #[arg(long)]
        prerequisites_missing: bool,
    },
    /// Start a new version of a package from the previous one.
    NewVersion {
        project: PathBuf,
        version: String,
        /// The new version's installer.
        #[arg(long, value_name = "FILE")]
        from: Option<PathBuf>,
    },
    /// Show what adtwrap reads from an installer.
    Inspect { installer: PathBuf },
    /// The package index of a company.
    Index {
        /// Rebuild it from the folders.
        #[arg(long)]
        rescan: bool,
        /// Only entries whose vendor, app or version contains this.
        filter: Option<String>,
    },
    /// Work step by step in one Windows Sandbox that stays open between steps.
    #[command(subcommand)]
    Sandbox(SandboxCmd),
    /// Software the app needs first, such as a Visual C++ or .NET runtime: the package
    /// installs it before its steps where it is missing.
    #[command(subcommand)]
    Prerequisite(PrerequisiteCmd),
    /// The PSADT command catalog.
    #[command(subcommand)]
    Catalog(CatalogCmd),
    /// Cleanup for what the last sandbox uninstall left behind: the steps adtwrap would
    /// add to the uninstall (Post-Uninstall), and what it leaves to you.
    Cleanup {
        #[arg(default_value = ".")]
        project: PathBuf,
        /// Add the suggested steps to the package's uninstall.
        #[arg(long)]
        apply: bool,
    },
    /// What a sandbox difference file (out\snap\*.tsv, or one from
    /// tools\Measure-SandboxNoise.ps1) shows after the ignore lists: everything left is
    /// either the package's or Windows noise not ignored yet.
    Footprint {
        file: PathBuf,
        /// Judge it as an uninstall: anything left is left behind.
        #[arg(long)]
        judge: bool,
        /// Only the built-in ignore list, not the company's.
        #[arg(long)]
        builtin: bool,
    },
    /// Publish a built package.
    #[command(subcommand)]
    Publish(PublishCmd),
    /// PSAppDeployToolkit versions available locally.
    Psadt,
    /// Turn deployment tools on or off.
    Features {
        #[arg(long, value_enum)]
        intune: Option<OnOff>,
        #[arg(long, value_enum)]
        sccm: Option<OnOff>,
        #[arg(long, value_enum)]
        workspaceone: Option<OnOff>,
    },
    /// Packages in WinGet, to create one from with `new --winget`.
    #[command(subcommand)]
    Winget(WingetCmd),
}

#[derive(Subcommand)]
enum WingetCmd {
    /// Search the winget source.
    Search { query: String },
    /// The versions of a package, newest first.
    Versions { id: String },
}

#[derive(Subcommand)]
enum PublishCmd {
    /// Add the package to Intune as a Windows app (Win32) through Microsoft Graph, signed in
    /// with the company's app registration. Opens the browser to sign in when needed.
    Intune {
        #[arg(default_value = ".")]
        project: PathBuf,
        /// How the new app supersedes the closest earlier version published from adtwrap:
        /// update installs over it, replace has Intune uninstall it first.
        #[arg(long, value_enum, default_value = "update")]
        supersede: SupersedeArg,
    },
    /// Check the built package and make the .intunewin file and the detection script for
    /// adding the app by hand in the Intune admin center, in a folder of your own.
    IntuneFiles {
        #[arg(default_value = ".")]
        project: PathBuf,
    },
    /// Check the built package and make the zip and the detection script to upload in the
    /// Workspace ONE UEM console, in a folder of your own.
    WorkspaceOne {
        #[arg(default_value = ".")]
        project: PathBuf,
    },
    /// Sign in to Intune for the company and remember it.
    SignIn,
    /// Forget the company's Intune sign-in on this machine.
    SignOut,
}

#[derive(Clone, Copy, ValueEnum)]
enum SupersedeArg {
    Update,
    Replace,
    None,
}

#[derive(Subcommand)]
enum PrerequisiteCmd {
    /// Copy an offline installer (EXE or MSI) into Files and add it as a prerequisite,
    /// with its silent arguments and detection rules where adtwrap knows them. The .appx or
    /// .msix of a framework an MSIX needs goes into the step that installs the MSIX.
    Add {
        installer: PathBuf,
        #[arg(default_value = ".")]
        project: PathBuf,
        /// Install it only where this variant applies.
        #[arg(long)]
        variant: Option<String>,
    },
}

#[derive(Subcommand)]
enum SandboxCmd {
    /// Start a session for a package: the sandbox opens with this build mapped and the
    /// machine is recorded before the first step.
    Start {
        #[arg(default_value = ".")]
        project: PathBuf,
        /// An earlier built version to have at hand for `step install-previous`.
        #[arg(long, value_name = "VERSION")]
        previous: Option<String>,
        /// Allow network access.
        #[arg(long)]
        network: bool,
        /// Do not record what the steps change.
        #[arg(long)]
        no_footprint: bool,
    },
    /// Run one step in the session's sandbox.
    Step {
        #[arg(value_enum)]
        step: SessionStepArg,
        #[arg(long, default_value = "Silent")]
        mode: String,
    },
    /// Record and show what differs from the start now, e.g. after trying the app.
    Changes,
    /// Put the package's current build into the sandbox for the next step.
    Update,
    /// Open the sandbox window again.
    Connect,
    /// Show the running session.
    Status,
    /// Close the sandbox and end the session.
    End,
    /// Unpack the MSI (or payload) the package's EXE setup carries, in a sandbox of its own,
    /// into Files\<setup>-unpacked. Nothing is installed.
    Unpack {
        #[arg(default_value = ".")]
        project: PathBuf,
    },
    /// Record an InstallShield answer file: the setup opens on the sandbox desktop, you go
    /// through it, and setup.iss comes back into Files beside the setup.
    Record {
        #[arg(default_value = ".")]
        project: PathBuf,
    },
}

/// Which sandbox tool a command asks for.
enum ToolKind {
    Unpack,
    Record,
}

#[derive(Clone, Copy, ValueEnum)]
enum CheckArg {
    /// Uninstall before anything is installed.
    UninstallMissing,
    /// Install a second time over the installed copy.
    Reinstall,
    /// Remove the app's program, repair, expect it back.
    Repair,
    /// Start the app and expect it to keep running (with a screenshot).
    Launch,
    /// Start the app, install again, expect the install to close it.
    CloseRunning,
    /// Run the per-user part again as the signed-in user, as at a new logon.
    NewLogon,
}

#[derive(Clone, Copy, ValueEnum)]
enum SessionStepArg {
    InstallPrevious,
    Install,
    Uninstall,
    Repair,
    Detect,
    /// Start the app on the sandbox desktop and take a screenshot.
    Launch,
}

#[derive(Subcommand)]
enum ReviewerCmd {
    /// The company's reviewers.
    List,
    /// Show the certificate you sign approvals with, made the first time, for whoever keeps
    /// the company's list.
    Certificate,
    /// Add a reviewer to the company's list. Check the fingerprint with the reviewer
    /// themselves, not only with whoever sent it.
    Add {
        name: String,
        /// The Windows account, such as CONTOSO\\user.
        account: String,
        /// The certificate's SHA-256, as `reviewer certificate` shows it.
        certificate_sha256: String,
    },
    /// Take a certificate off the list; what was approved with it no longer counts.
    Remove { certificate_sha256: String },
}

#[derive(Subcommand)]
enum CompanyCmd {
    /// Register a company folder that is set up already; with --create, set up a new one.
    Add {
        name: String,
        root: PathBuf,
        /// Set the folder up as a new company when it is not one yet.
        #[arg(long)]
        create: bool,
    },
    /// List the company folders in a folder a team keeps them in; with --add, register them.
    Find {
        root: PathBuf,
        /// Register every company found, under the name it has in its own settings.
        #[arg(long)]
        add: bool,
    },
    List,
    /// Make a company the active one.
    Use {
        name: String,
    },
    /// Show the servers and the signing certificate in the company's settings that you have
    /// not confirmed; with --accept, confirm them. Signing and Configuration Manager wait
    /// for it, since anyone who can write in the company folder can change them.
    Trust {
        /// The company; the active one when left out.
        name: Option<String>,
        #[arg(long)]
        accept: bool,
    },
    /// Forget a company. Its folder is left alone.
    Remove {
        name: String,
    },
}

#[derive(Subcommand)]
enum CatalogCmd {
    List { filter: Option<String> },
    Show { name: String },
}

#[derive(Clone, Copy, ValueEnum)]
enum ArchArg {
    X86,
    X64,
    Arm64,
}

#[derive(Clone, Copy, ValueEnum)]
enum PlaceArg {
    Local,
    Sandbox,
}

#[derive(Clone, Copy, ValueEnum)]
enum SourceArg {
    Auto,
    LocalModule,
    Download,
}

#[derive(Clone, Copy, ValueEnum)]
enum OnOff {
    On,
    Off,
}

fn main() -> ExitCode {
    adtwrap_process::system32_only();
    match run(Cli::parse()) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<ExitCode> {
    let settings_dir = cli
        .settings
        .clone()
        .unwrap_or_else(adtwrap_workspace::app_data);
    let mut settings = Settings::load(&settings_dir)?;
    // Not for company commands: they save the settings, and the flag is for this run only.
    if let Some(mb) = cli.sandbox_memory
        && !matches!(cli.command, Command::Company(_))
    {
        settings.sandbox.memory_mb = mb;
    }
    let env = Env::current();

    match cli.command {
        Command::Company(cmd) => company_cmd(cmd, &mut settings, &settings_dir)?,
        Command::Sandbox(cmd) => return sandbox_cmd(cmd, &settings, cli.company.as_deref(), &env),
        Command::Prerequisite(PrerequisiteCmd::Add {
            installer,
            project,
            variant,
        }) => {
            let changes =
                adtwrap_app::prereq::add_prerequisite(&project, &installer, variant.as_deref())?;
            for change in changes {
                println!("  - {change}");
            }
        }
        Command::Publish(cmd) => publish_cmd(cmd, &settings, cli.company.as_deref(), &env)?,
        Command::Winget(WingetCmd::Search { query }) => {
            let hits = adtwrap_app::winget::search(&query)?;
            if hits.is_empty() {
                println!("nothing in WinGet matches {query}");
            }
            for h in hits {
                println!("{:<40} {:<40} {}", h.name, h.id, h.version);
            }
        }
        Command::Winget(WingetCmd::Versions { id }) => {
            for v in adtwrap_app::winget::versions(&id)? {
                println!("{v}");
            }
        }
        Command::New {
            from,
            winget,
            installer_type,
            vendor,
            name,
            app_version,
            arch,
            lang,
            template,
        } => {
            let company = pick_company(&settings, cli.company.as_deref(), None)?;
            let req = NewRequest {
                installer: from,
                vendor,
                name,
                version: app_version,
                arch: arch.map(|a| match a {
                    ArchArg::X86 => Arch::X86,
                    ArchArg::X64 => Arch::X64,
                    ArchArg::Arm64 => Arch::Arm64,
                }),
                lang,
                template,
                install_as: None,
                personal: settings.package_defaults.clone(),
            };
            let made = match winget {
                Some(id) => {
                    println!("downloading {id} with winget...");
                    // The version given is WinGet's; the package takes the manifest's.
                    let version = req.version.clone();
                    let req = NewRequest {
                        version: None,
                        ..req
                    };
                    adtwrap_app::winget::new_package(
                        &company,
                        &id,
                        version.as_deref(),
                        installer_type.as_deref(),
                        req,
                        &env,
                    )?
                }
                None => adtwrap_app::new_package(&company, &req, &env)?,
            };
            println!("created {}", made.project_dir.display());
            for (field, source) in &made.provenance {
                println!("  {field:<30} from {source}");
            }
            for note in &made.notes {
                println!("  note: {note}");
            }
        }
        Command::Import {
            installer,
            project,
            variant,
        } => {
            let changes = if variant {
                adtwrap_app::import_variant(&project, &installer)?
            } else {
                adtwrap_app::import_installer(&project, &installer)?
            };
            for change in changes {
                println!("  - {change}");
            }
        }
        Command::Reviewer(cmd) => {
            use adtwrap_app::reviewers;
            if matches!(cmd, ReviewerCmd::Certificate) {
                let c = reviewers::my_certificate(&env)?;
                println!("account:     {}", c.account);
                println!("certificate: {}", c.sha256);
                println!("expires:     {}", c.expires);
                return Ok(ExitCode::SUCCESS);
            }
            let company = pick_company(&settings, cli.company.as_deref(), None)?;
            let company = match cmd {
                ReviewerCmd::Add {
                    name,
                    account,
                    certificate_sha256,
                } => reviewers::add(&company, &name, &account, &certificate_sha256)?,
                ReviewerCmd::Remove { certificate_sha256 } => {
                    reviewers::remove(&company, &certificate_sha256)?
                }
                ReviewerCmd::List | ReviewerCmd::Certificate => company,
            };
            if company.config.reviewers.is_empty() {
                println!("{} lists no reviewers", company.name);
            }
            for r in &company.config.reviewers {
                println!("{}  {}  {}", r.name, r.account, r.certificate_sha256);
            }
        }
        Command::Approve {
            project,
            note,
            status,
            build,
        } => {
            use adtwrap_app::approval::{Shown, State};
            let company = pick_company(&settings, cli.company.as_deref(), Some(&project))?;
            if !status {
                if build.is_none() && adtwrap_app::approval::required(&company) {
                    return Err(adtwrap_app::Error::Other(
                        "say which build you reviewed: adtwrap approve --status shows it, and --build takes its SHA-256".into(),
                    )
                    .into());
                }
                let a = adtwrap_app::approval::approve(
                    &settings,
                    &company,
                    &project,
                    &note,
                    Shown {
                        manifest_sha256: build.as_deref().map(str::trim),
                        project: None,
                    },
                    &env,
                )?;
                println!(
                    "approved by {} (build of {} by {})",
                    a.by, a.built_at, a.built_by
                );
                return Ok(ExitCode::SUCCESS);
            }
            let about = adtwrap_app::approval::about(&company, &project)?;
            if !about.manifest_sha256.is_empty() {
                println!("build: {}", about.manifest_sha256);
            }
            for l in &about.lines {
                println!("{l}");
            }
            match adtwrap_app::approval::state(&company, &project)? {
                State::NotBuilt => println!("not built"),
                State::NotApproved { built_by, .. } => {
                    println!("not approved (built by {built_by})")
                }
                State::Approved { approval: a } => println!(
                    "approved by {} at {}{}",
                    a.by,
                    a.at,
                    if a.note.is_empty() {
                        String::new()
                    } else {
                        format!(": {}", a.note)
                    }
                ),
                State::Unverified { why, .. } => println!("not approved: {why}"),
                State::Stale {
                    approval: a,
                    built_by,
                    ..
                } => println!(
                    "not approved: {} approved an earlier build; this one was built by {built_by}",
                    a.by
                ),
            }
            if adtwrap_app::approval::required(&company) {
                println!("the company requires an approval before publishing");
            }
        }
        Command::Validate { project, strict } => {
            let diags = adtwrap_app::validate(&settings, &project)?;
            for d in &diags {
                println!("{d}");
            }
            let errors = diags
                .iter()
                .filter(|d| d.severity == Severity::Error)
                .count();
            println!("{errors} error(s), {} warning(s)", diags.len() - errors);
            if errors > 0 || (strict && !diags.is_empty()) {
                return Ok(ExitCode::FAILURE);
            }
        }
        Command::Test {
            project,
            place,
            steps,
            mode,
            network,
            keep_open,
            previous,
            no_footprint,
            check,
            apply_findings,
            prerequisites_missing,
        } => {
            let company = pick_company(&settings, cli.company.as_deref(), Some(&project))?;
            let steps = steps
                .iter()
                .map(|s| {
                    let kind = match s.trim().to_ascii_lowercase().as_str() {
                        "install" => "Install",
                        "uninstall" => "Uninstall",
                        "repair" => "Repair",
                        other => bail!("unknown step `{other}`; use install, uninstall or repair"),
                    };
                    Ok(adtwrap_app::Step::new(kind, &mode))
                })
                .collect::<Result<Vec<_>>>()?;
            let opts = adtwrap_app::TestOptions {
                place: match place {
                    PlaceArg::Local => adtwrap_app::Place::Local,
                    PlaceArg::Sandbox => adtwrap_app::Place::Sandbox,
                },
                steps,
                networking: network,
                keep_open,
                previous,
                footprint: !no_footprint,
                checks: check
                    .into_iter()
                    .map(|c| match c {
                        CheckArg::UninstallMissing => adtwrap_app::Check::UninstallMissing,
                        CheckArg::Reinstall => adtwrap_app::Check::Reinstall,
                        CheckArg::Repair => adtwrap_app::Check::Repair,
                        CheckArg::Launch => adtwrap_app::Check::Launch,
                        CheckArg::CloseRunning => adtwrap_app::Check::CloseRunning,
                        CheckArg::NewLogon => adtwrap_app::Check::NewLogon,
                    })
                    .collect(),
                prerequisites_first: !prerequisites_missing,
            };
            let mut log = |line: &str| println!("  {line}");
            let runs = adtwrap_app::test(
                &settings,
                &company,
                &project,
                &opts,
                &env,
                &std::sync::atomic::AtomicBool::new(false),
                &mut log,
            )?;
            let mut left_behind = false;
            let mut failed_checks = 0;
            let mut failed_steps = Vec::new();
            let framework = adtwrap_core::ProjectDir::open(&project)
                .ok()
                .and_then(|pd| pd.project.source.and_then(|s| s.framework));
            for r in &runs {
                println!(
                    "{} {}: exit code {}, detection {}",
                    r.kind, r.mode, r.exit_code, r.detection
                );
                print_exit_code(r.exit_code, framework.as_deref());
                if let Some(z) = &r.logs {
                    println!("  logs: Documentation\\{}", z.replace('/', "\\"));
                }
                if let Some(c) = &r.check {
                    print_check(c);
                    failed_checks += usize::from(!c.passed);
                } else if step_failed(r.exit_code, None, None) {
                    failed_steps.push(format!("{} ({})", r.kind, r.exit_code));
                }
                if let Some(fp) = &r.footprint {
                    print_footprint(fp);
                    left_behind |= fp.verdict == Verdict::LeftBehind;
                }
            }
            if apply_findings {
                let dir = adtwrap_core::ProjectDir::open(&project)?.root;
                for note in adtwrap_app::apply_test_findings(&company, &dir)? {
                    println!("findings: {note}");
                }
            }
            if !failed_steps.is_empty() {
                bail!(
                    "{} step(s) failed: {}",
                    failed_steps.len(),
                    failed_steps.join(", ")
                );
            }
            if failed_checks > 0 {
                bail!("{failed_checks} check(s) failed");
            }
            if left_behind {
                bail!(
                    "the uninstall left something behind; add what may stay to [test] ignore in adtwrap.toml or to the company's .adtwrap\\{}",
                    adtwrap_app::FOOTPRINT_IGNORE
                );
            }
        }
        Command::Build {
            project,
            psadt_version,
            source,
            note,
        } => {
            let company = pick_company(&settings, cli.company.as_deref(), Some(&project))?;
            let opts = BuildOptions {
                psadt_version,
                source: source.map(|s| match s {
                    SourceArg::Auto => PsadtSource::Auto,
                    SourceArg::LocalModule => PsadtSource::LocalModule,
                    SourceArg::Download => PsadtSource::Download,
                }),
                change_note: note,
                sign: None,
                sign_in: if adtwrap_app::sign::needs_login(&company) {
                    Some(ask_sign_in(&company)?)
                } else {
                    None
                },
            };
            let mut log = |line: &str| println!("  {line}");
            match adtwrap_app::build(&settings, &company, &project, &opts, &env, &mut log) {
                Ok(report) => {
                    for w in &report.warnings {
                        println!("{w}");
                    }
                    println!("release: {}", report.release.display());
                }
                Err(adtwrap_app::Error::Invalid(n, errors)) => {
                    for e in errors {
                        println!("{e}");
                    }
                    bail!("the project has {n} error(s); nothing was built");
                }
                Err(e) => return Err(e.into()),
            }
        }
        Command::NewVersion {
            project,
            version,
            from,
        } => {
            let company = pick_company(&settings, cli.company.as_deref(), Some(&project))?;
            let (dir, changes) =
                adtwrap_app::new_version(&company, &project, &version, from.as_deref())?;
            println!("created {}", dir.display());
            for c in changes {
                println!("  - {c}");
            }
        }
        Command::Inspect { installer } => {
            let info = adtwrap_inspect::inspect(&installer)?;
            let proposal = adtwrap_inspect::suggest(&info);
            println!("{}", serde_json_pretty(&info));
            println!(
                "proposed: {} | {} | {} | {}",
                proposal.project.app.vendor,
                proposal.project.app.name,
                proposal.project.app.version,
                proposal.project.app.arch.as_str()
            );
        }
        Command::Index { rescan, filter } => {
            let company = pick_company(&settings, cli.company.as_deref(), None)?;
            let index = match (rescan, adtwrap_workspace::index::Index::load(&company.root)) {
                (false, Some(i)) => i,
                _ => {
                    let i = adtwrap_workspace::index::scan(&company.root)?;
                    i.save(&company.root)?;
                    i
                }
            };
            let f = filter.map(|f| f.to_ascii_lowercase());
            let listed: Vec<_> = index
                .entries
                .iter()
                .filter(|e| {
                    f.as_ref().is_none_or(|f| {
                        format!("{} {} {}", e.vendor, e.app, e.version)
                            .to_ascii_lowercase()
                            .contains(f)
                    })
                })
                .collect();
            for e in &listed {
                println!(
                    "{:<6} {:<28} {:<32} {:<16} {}",
                    format!("{:?}", e.status).to_lowercase(),
                    e.vendor,
                    e.app,
                    e.version,
                    e.built.as_deref().unwrap_or("-")
                );
            }
            let mut apps: Vec<(String, String)> = listed
                .iter()
                .map(|e| (e.vendor.to_ascii_lowercase(), e.app.to_ascii_lowercase()))
                .collect();
            apps.sort();
            apps.dedup();
            println!("{} apps, {} versions", apps.len(), listed.len());
        }
        Command::Catalog(cmd) => {
            let cat = adtwrap_catalog::get_or_latest(&settings.psadt.default_version);
            match cmd {
                CatalogCmd::List { filter } => {
                    let f = filter.map(|f| f.to_ascii_lowercase());
                    for c in cat.commands.iter().filter(|c| {
                        f.as_ref()
                            .is_none_or(|f| c.name.to_ascii_lowercase().contains(f))
                    }) {
                        println!("{:<40} {}", c.name, c.synopsis.as_deref().unwrap_or(""));
                    }
                }
                CatalogCmd::Show { name } => {
                    let c = cat
                        .command(&name)
                        .with_context(|| format!("no command `{name}` in PSADT {}", cat.version))?;
                    println!("{}\n  {}\n", c.name, c.synopsis.as_deref().unwrap_or(""));
                    let required = adtwrap_catalog::required_params(c);
                    for p in &c.parameters {
                        let set = p
                            .validate_set
                            .as_ref()
                            .map(|s| format!(" [{}]", s.join("|")))
                            .unwrap_or_default();
                        let req = if required.contains(&p.name.as_str()) {
                            " (required)"
                        } else {
                            ""
                        };
                        println!("  -{:<32} {}{set}{req}", p.name, p.ty);
                    }
                }
            }
        }
        Command::Cleanup { project, apply } => {
            let company = pick_company(&settings, cli.company.as_deref(), Some(&project))?;
            let dir = adtwrap_core::ProjectDir::open(&project)?.root;
            let settings = adtwrap_app::effective(&settings, &company);
            let version = &settings.psadt.default_version;
            let c = adtwrap_app::cleanup::cleanup_suggestions(&company, &dir, version)?;
            if c.suggestions.is_empty() && c.notes.is_empty() {
                println!(
                    "nothing to clean up: the last uninstall in Windows Sandbox was clean, or there is none"
                );
            }
            if !c.suggestions.is_empty() {
                println!("from the uninstall tested {}:", c.when);
            }
            for s in &c.suggestions {
                println!("  {}", s.title);
                for line in s.code.lines() {
                    println!("      {line}");
                }
            }
            for n in &c.notes {
                println!("  note: {n}");
            }
            if apply {
                let added = adtwrap_app::cleanup::apply_cleanup(&company, &dir, version)?;
                println!(
                    "added {} step(s) to the uninstall (Post-Uninstall)",
                    added.len()
                );
            }
        }
        Command::Footprint {
            file,
            judge,
            builtin,
        } => {
            let company = if builtin {
                None
            } else {
                settings
                    .active()
                    .map(|c| Company::open(&c.name, &c.root))
                    .transpose()?
            };
            let fp = adtwrap_app::footprint_of_file(&file, company.as_ref(), judge)?;
            println!("{} ignored", fp.ignored);
            print_footprint(&fp);
            if fp.verdict == Verdict::LeftBehind {
                return Ok(ExitCode::FAILURE);
            }
        }
        Command::Psadt => {
            let cache = adtwrap_app::cache_dir(&settings);
            println!(
                "cache ({}): {}",
                cache.display(),
                list(&adtwrap_psadt::cached_versions(&cache))
            );
            println!(
                "local module: {}",
                list(&adtwrap_psadt::local_module_versions())
            );
            println!(
                "default: {} (source {:?})",
                settings.psadt.default_version, settings.psadt.source
            );
        }
        Command::Features {
            intune,
            sccm,
            workspaceone,
        } => {
            if let Some(v) = intune {
                settings.features.intune = matches!(v, OnOff::On);
            }
            if let Some(v) = sccm {
                settings.features.sccm = matches!(v, OnOff::On);
            }
            if let Some(v) = workspaceone {
                settings.features.workspaceone = matches!(v, OnOff::On);
            }
            if intune.is_some() || sccm.is_some() || workspaceone.is_some() {
                settings.save(&settings_dir)?;
            }
            println!(
                "intune:       {}\nsccm:         {}\nworkspaceone: {}",
                on_off(settings.features.intune),
                on_off(settings.features.sccm),
                on_off(settings.features.workspaceone)
            );
        }
    }
    Ok(ExitCode::SUCCESS)
}

/// Asks for the SignServer user name and password in the terminal. The password is read by
/// PowerShell's `Read-Host -AsSecureString`, so it is not echoed; nothing is stored.
fn ask_sign_in(company: &Company) -> Result<adtwrap_app::sign::Login> {
    use std::io::Write as _;
    // An address the packager has not confirmed gets no password.
    adtwrap_app::sign::check(company)?;
    let url = adtwrap_app::sign::signserver_url(company)?;
    eprint!("SignServer sign-in for {url}\n  user name: ");
    std::io::stderr().flush().ok();
    let mut user = String::new();
    std::io::stdin().read_line(&mut user)?;
    let user = user.trim().to_string();
    if user.is_empty() {
        bail!("signing: no user name was given");
    }
    let script = "$p = Read-Host '  password' -AsSecureString; \
        $b = [Runtime.InteropServices.Marshal]::SecureStringToBSTR($p); \
        try { $u = [Text.Encoding]::UTF8.GetBytes([Runtime.InteropServices.Marshal]::PtrToStringBSTR($b)); \
        $o = [Console]::OpenStandardOutput(); $o.Write($u, 0, $u.Length); $o.Flush() } \
        finally { [Runtime.InteropServices.Marshal]::ZeroFreeBSTR($b) }";
    let out = adtwrap_process::powershell_command()
        .args(["-NoProfile", "-Command", script])
        .stdin(std::process::Stdio::inherit())
        .stderr(std::process::Stdio::inherit())
        .output()
        .context("signing: asking for the password")?;
    if !out.status.success() {
        bail!("signing: the password was not read");
    }
    Ok(adtwrap_app::sign::Login {
        url: url.to_string(),
        user,
        password: String::from_utf8_lossy(&out.stdout).into_owned(),
    })
}

fn company_cmd(cmd: CompanyCmd, settings: &mut Settings, dir: &Path) -> Result<()> {
    match cmd {
        CompanyCmd::Add { name, root, create } => {
            let root = std::path::absolute(&root)?;
            if !Company::is_company(&root) && !create {
                bail!(
                    "{} is not a company folder (it has no .adtwrap\\company.toml); check the path, or set it up as a new company with --create",
                    root.display()
                );
            }
            // Checked before anything is made in the folder.
            settings.add_company(&name, &root)?;
            let new = !Company::is_company(&root);
            let mut company = Company::init(&name, &root)?;
            if new {
                // The name the next packager to find the folder gets for it.
                company.config.name = Some(name.clone());
                company.save()?;
            }
            settings.save(dir)?;
            println!("added {name} at {}", root.display());
        }
        CompanyCmd::Find { root, add } => {
            let root = std::path::absolute(&root)?;
            let found = adtwrap_workspace::company::discover(&root)?;
            if found.is_empty() {
                println!("no company folders in {}", root.display());
            }
            for f in &found {
                let state = match (&f.problem, settings.company_at(&f.root)) {
                    (Some(problem), _) => format!("cannot be read: {problem}"),
                    (None, Some(c)) => format!("added as {}", c.name),
                    (None, None) if add => {
                        settings.add_company(&f.name, &f.root)?;
                        "added".to_string()
                    }
                    (None, None) => "not added".to_string(),
                };
                println!("{:<20} {}  ({state})", f.name, f.root.display());
            }
            if add {
                if !settings.company_roots.contains(&root) {
                    settings.company_roots.push(root);
                }
                settings.save(dir)?;
            }
        }
        CompanyCmd::List => {
            let active = settings.active().map(|c| c.name.clone());
            for c in &settings.companies {
                let mark = if Some(&c.name) == active.as_ref() {
                    "*"
                } else {
                    " "
                };
                println!("{mark} {:<20} {}", c.name, c.root.display());
            }
        }
        CompanyCmd::Use { name } => {
            let found = settings
                .company(&name)
                .map(|c| c.name.clone())
                .with_context(|| format!("no company `{name}`"))?;
            settings.active_company = Some(found);
            settings.save(dir)?;
        }
        CompanyCmd::Trust { name, accept } => {
            use adtwrap_app::trust;
            let company = pick_company(settings, name.as_deref(), None)?;
            let pending = trust::pending(&company, &trust::Setting::ALL);
            for p in &pending {
                println!("{p}");
            }
            if pending.is_empty() {
                println!("{}: nothing to confirm", company.name);
            } else if accept {
                trust::confirm(&company, &pending)?;
                println!("{}: confirmed", company.name);
            } else {
                println!(
                    "Check them with whoever looks after the company's settings, then run this again with --accept."
                );
            }
        }
        CompanyCmd::Remove { name } => {
            if !settings.remove_company(&name) {
                bail!("no company `{name}`");
            }
            settings.save(dir)?;
            println!("forgot {name}; its folder was not touched");
        }
    }
    Ok(())
}

fn pick_company(
    settings: &Settings,
    named: Option<&str>,
    project: Option<&Path>,
) -> Result<Company> {
    let r = match named {
        Some(n) => settings
            .company(n)
            .cloned()
            .with_context(|| format!("no company `{n}`; add it with `adtwrap company add`"))?,
        None => project
            .and_then(|p| adtwrap_app::company_for(settings, p))
            .or_else(|| settings.active().cloned())
            .context("no company is set up; add one with `adtwrap company add <NAME> <FOLDER>`")?,
    };
    Ok(Company::open(&r.name, &r.root)?)
}

fn list(v: &[String]) -> String {
    if v.is_empty() {
        "none".into()
    } else {
        v.join(", ")
    }
}

fn on_off(b: bool) -> &'static str {
    if b { "on" } else { "off" }
}

fn serde_json_pretty<T: serde::Serialize>(v: &T) -> String {
    serde_json::to_string_pretty(v).unwrap_or_default()
}

/// A footprint as the test run prints it: the verdict, then the lines, at most 40.
fn print_footprint(fp: &Footprint) {
    match fp.verdict {
        Verdict::Clean => println!("  clean: nothing left behind"),
        Verdict::LeftBehind => println!("  LEFT BEHIND ({} entries):", fp.total),
        Verdict::Changes if fp.lines.is_empty() => println!("  changed nothing"),
        Verdict::Changes => println!("  changed {} entries:", fp.total),
    }
    for name in &fp.shared {
        println!("  shared framework, stays for other apps: {name}");
    }
    for l in fp.lines.iter().take(40) {
        let inside = if l.children > 0 {
            format!(" (+{} inside)", l.children)
        } else {
            String::new()
        };
        println!(
            "    {} {:<17} {}{inside}",
            l.change.sign(),
            l.category.label(),
            l.item
        );
    }
    let more = fp.lines.len().saturating_sub(40) + fp.more as usize;
    if more > 0 {
        println!("    … and {more} more (all of it: {})", fp.file);
    }
}

fn publish_cmd(
    cmd: PublishCmd,
    settings: &Settings,
    company: Option<&str>,
    env: &Env,
) -> Result<()> {
    use adtwrap_app::intune::{self, Supersede};
    use adtwrap_intune::graph::Progress;
    // Ctrl+C ends the process; nothing else cancels here.
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let sign_in = |company: &Company| -> Result<()> {
        // No tenant or app registration: said before any browser is mentioned.
        intune::client(company)?;
        println!(
            "Sign in to Intune for {} in the browser that opens…",
            company.name
        );
        let account = intune::sign_in(company, &cancel)?;
        println!(
            "signed in as {}",
            account.as_deref().unwrap_or("(unknown account)")
        );
        if !company.config.intune.remembers_sign_in() {
            println!(
                "{} does not remember Intune sign-ins: this one lasts until this command ends",
                company.name
            );
        }
        Ok(())
    };
    match cmd {
        PublishCmd::SignIn => sign_in(&pick_company(settings, company, None)?)?,
        PublishCmd::WorkspaceOne { project } => {
            let company = pick_company(settings, company, Some(&project))?;
            let up = adtwrap_app::publish::ws1_upload(settings, &company, &project, env)?;
            println!("checked against the build; upload these in the UEM console:");
            println!("  {}", up.zip.display());
            println!("  {}", up.detect_script.display());
        }
        PublishCmd::IntuneFiles { project } => {
            let company = pick_company(settings, company, Some(&project))?;
            let up = adtwrap_app::publish::intune_upload(settings, &company, &project, env)?;
            println!("checked against the build; upload these in the Intune admin center:");
            println!("  {}", up.intunewin.display());
            println!("  {}", up.detect_script.display());
        }
        PublishCmd::SignOut => {
            let company = pick_company(settings, company, None)?;
            intune::sign_out(&company)?;
            println!("signed out of Intune for {}", company.name);
        }
        PublishCmd::Intune { project, supersede } => {
            let company = pick_company(settings, company, Some(&project))?;
            // Signed in before the long check and pack, so nothing waits on the browser
            // later; the token itself is fetched once the package is packed.
            if intune::account(&company).is_none() {
                sign_in(&company)?;
            }
            let mut token = || -> adtwrap_app::Result<String> {
                intune::access_token(&company)?.ok_or_else(|| {
                    adtwrap_app::Error::Other(
                        "the Intune sign-in no longer works; run `adtwrap publish sign-in`".into(),
                    )
                })
            };
            let supersede = match supersede {
                SupersedeArg::Update => Supersede::Update,
                SupersedeArg::Replace => Supersede::Replace,
                SupersedeArg::None => Supersede::Off,
            };
            let mut last = 0u64;
            let mut progress = |p: Progress| match p {
                Progress::Step(s) => println!("  {s}"),
                Progress::Warning(w) => println!("  warning: {w}"),
                Progress::Uploaded { done, total } => {
                    let pct = done * 100 / total.max(1);
                    if pct >= last + 10 || done == total {
                        last = pct;
                        println!("  uploaded {pct}% ({} of {} MB)", done >> 20, total >> 20);
                    }
                }
            };
            let out = intune::publish(
                settings,
                &company,
                &project,
                env,
                &mut token,
                supersede,
                &cancel,
                &mut progress,
            )?;
            if let Some(p) = &out.superseded {
                println!("supersedes version {} (app {})", p.version, p.app_id);
            }
            println!("published to Intune: app {}", out.app_id);
            println!("{}", out.url);
        }
    }
    Ok(())
}

fn sandbox_cmd(
    cmd: SandboxCmd,
    settings: &Settings,
    company: Option<&str>,
    env: &Env,
) -> Result<ExitCode> {
    let mut log = |line: &str| println!("  {line}");
    let cmd_kind = match &cmd {
        SandboxCmd::Record { .. } => ToolKind::Record,
        _ => ToolKind::Unpack,
    };
    let session_company = || -> Result<Company> {
        let s = adtwrap_app::session_status(settings)
            .context("no sandbox session; start one with `adtwrap sandbox start`")?;
        pick_company(settings, company, Some(&s.session.project_dir))
    };
    let step = |step: SessionStep, mode: &str, log: &mut dyn FnMut(&str)| -> Result<ExitCode> {
        let c = session_company()?;
        let r = adtwrap_app::session_step(settings, &c, step, mode, log)?;
        println!(
            "{} {}: exit code {}, detection {}",
            r.kind, r.mode, r.exit_code, r.detection
        );
        print_exit_code(r.exit_code, None);
        if let Some(c) = &r.check {
            print_check(c);
        }
        if let Some(fp) = &r.footprint {
            print_footprint(fp);
        }
        let failed = step_failed(
            r.exit_code,
            r.check.as_ref().map(|c| c.passed),
            r.footprint.as_ref().map(|fp| fp.verdict),
        );
        Ok(if failed {
            ExitCode::FAILURE
        } else {
            ExitCode::SUCCESS
        })
    };
    match cmd {
        SandboxCmd::Start {
            project,
            previous,
            network,
            no_footprint,
        } => {
            let c = pick_company(settings, company, Some(&project))?;
            let opts = adtwrap_app::SessionOptions {
                networking: network,
                previous,
                footprint: !no_footprint,
            };
            let s = adtwrap_app::session_start(settings, &c, &project, &opts, env, &mut log)?;
            println!(
                "session for {} in sandbox {}; next: `adtwrap sandbox step install`",
                s.session.package, s.session.sandbox.id
            );
        }
        SandboxCmd::Step { step: which, mode } => {
            let which = match which {
                SessionStepArg::InstallPrevious => SessionStep::InstallPrevious,
                SessionStepArg::Install => SessionStep::Install,
                SessionStepArg::Uninstall => SessionStep::Uninstall,
                SessionStepArg::Repair => SessionStep::Repair,
                SessionStepArg::Detect => SessionStep::Detect,
                SessionStepArg::Launch => SessionStep::Launch,
            };
            return step(which, &mode, &mut log);
        }
        SandboxCmd::Changes => return step(SessionStep::Changes, "Silent", &mut log),
        SandboxCmd::Update => {
            let c = session_company()?;
            adtwrap_app::session_update_package(settings, &c, &mut log)?;
        }
        SandboxCmd::Connect => adtwrap_app::session_connect(settings)?,
        SandboxCmd::Status => match adtwrap_app::session_status(settings) {
            Some(s) => println!(
                "{} · sandbox {} ({}) · {} step(s) · started {}",
                s.session.package,
                s.session.sandbox.id,
                if s.alive {
                    "running"
                } else {
                    "gone; end the session"
                },
                s.session.sandbox.steps,
                s.session.when
            ),
            None => println!("no sandbox session"),
        },
        SandboxCmd::End => {
            adtwrap_app::session_end(settings)?;
            println!("session ended; the sandbox is closed");
        }
        SandboxCmd::Unpack { project } | SandboxCmd::Record { project } => {
            use adtwrap_app::tools::SandboxTool;
            let which = if matches!(cmd_kind, ToolKind::Record) {
                SandboxTool::Record
            } else {
                SandboxTool::Extract
            };
            let c = pick_company(settings, company, Some(&project))?;
            let cancel = std::sync::atomic::AtomicBool::new(false);
            let o =
                adtwrap_app::tools::sandbox_tool(settings, &c, &project, which, &cancel, &mut log)?;
            for f in &o.files {
                println!("  {f}");
            }
            println!("{}", o.note);
        }
    }
    Ok(ExitCode::SUCCESS)
}

/// Whether a step of a test or session failed, judged as the window does: a step with a check by that
/// check, another by its exit code (a restart asked for is a success), and either when it
/// left something behind.
fn step_failed(exit_code: i64, check_passed: Option<bool>, footprint: Option<Verdict>) -> bool {
    !check_passed.unwrap_or_else(|| adtwrap_types::exit_codes::is_success(exit_code))
        || footprint == Some(Verdict::LeftBehind)
}

/// What an exit code other than success means, when adtwrap knows it.
fn print_exit_code(code: i64, framework: Option<&str>) {
    use adtwrap_types::exit_codes::{explain, is_success};
    if !is_success(code)
        && let Some(t) = explain(code, framework)
    {
        println!("  exit code {code}: {t}");
    }
}

fn print_check(c: &adtwrap_app::CheckResult) {
    println!(
        "  {} {}: {}",
        if c.passed { "passed" } else { "FAILED" },
        c.name,
        c.detail
    );
}

#[cfg(test)]
mod tests {
    use super::{Verdict, step_failed, terminal_safe};

    #[test]
    fn a_step_fails_by_its_check_exit_code_or_leftovers() {
        for ok in [0, 1641, 3010] {
            assert!(!step_failed(ok, None, None));
        }
        // Stopped after the time limit, and an error in the deployment script.
        assert!(step_failed(-2, None, None) && step_failed(60001, None, None));
        // Uninstalling what is not there may say so.
        assert!(!step_failed(1605, Some(true), None));
        assert!(step_failed(0, Some(false), None));
        assert!(step_failed(0, None, Some(Verdict::LeftBehind)));
    }

    #[test]
    fn control_characters_are_shown_not_sent() {
        assert_eq!(terminal_safe("7-Zip 24.09\tx64\n"), "7-Zip 24.09\tx64\n");
        assert_eq!(terminal_safe("Contoso — Ünïcode"), "Contoso — Ünïcode");
        assert_eq!(
            terminal_safe("a\u{1b}]8;;http://x\u{7}b\r\u{7f}\u{9b}c"),
            r"a\u{1b}]8;;http://x\u{7}b\u{d}\u{7f}\u{9b}c"
        );
    }
}
