//! adtwrap.exe, the command line over adtwrap-app.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use adtwrap_app::{BuildOptions, Env, NewRequest};
use adtwrap_catalog::CatalogExt;
use adtwrap_types::{Arch, Severity};
use adtwrap_workspace::settings::PsadtSource;
use adtwrap_workspace::{Company, Settings};
use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand, ValueEnum};

#[derive(Parser)]
#[command(
    name = "adtwrap",
    version,
    about = "Wrap MSI and EXE installers in PSAppDeployToolkit v4 packages"
)]
struct Cli {
    /// Folder holding settings.toml (default: %APPDATA%\adtwrap).
    #[arg(long, global = true, value_name = "DIR")]
    settings: Option<PathBuf>,

    /// Company to work in (default: the one holding the project, else the active one).
    #[arg(long, short = 'c', global = true)]
    company: Option<String>,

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
        /// MSI or EXE to read and copy into Files.
        #[arg(long, value_name = "FILE")]
        from: Option<PathBuf>,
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
    },
    /// Check a project; exits non-zero on errors (or warnings with --strict).
    Validate {
        #[arg(default_value = ".")]
        project: PathBuf,
        #[arg(long)]
        strict: bool,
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
    /// The PSADT command catalog.
    #[command(subcommand)]
    Catalog(CatalogCmd),
    /// PSAppDeployToolkit versions available locally.
    Psadt,
    /// Turn deployment tools on or off.
    Features {
        #[arg(long, value_enum)]
        intune: Option<OnOff>,
        #[arg(long, value_enum)]
        sccm: Option<OnOff>,
    },
}

#[derive(Subcommand)]
enum CompanyCmd {
    /// Register a company folder (created if missing).
    Add {
        name: String,
        root: PathBuf,
    },
    List,
    /// Make a company the active one.
    Use {
        name: String,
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
    let env = Env::current();

    match cli.command {
        Command::Company(cmd) => company_cmd(cmd, &mut settings, &settings_dir)?,
        Command::New {
            from,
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
            };
            let made = adtwrap_app::new_package(&company, &req, &env)?;
            println!("created {}", made.project_dir.display());
            for (field, source) in &made.provenance {
                println!("  {field:<30} from {source}");
            }
            for note in &made.notes {
                println!("  note: {note}");
            }
        }
        Command::Import { installer, project } => {
            for change in adtwrap_app::import_installer(&project, &installer)? {
                println!("  - {change}");
            }
        }
        Command::Validate { project, strict } => {
            let diags = adtwrap_app::validate(&project, &settings.psadt.default_version)?;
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
            };
            let mut log = |line: &str| println!("  {line}");
            let runs = adtwrap_app::test(&settings, &company, &project, &opts, &env, &mut log)?;
            for r in &runs {
                println!(
                    "{} {}: exit code {}, detection {}",
                    r.kind, r.mode, r.exit_code, r.detection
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
            for e in index.entries.iter().filter(|e| {
                f.as_ref().is_none_or(|f| {
                    format!("{} {} {}", e.vendor, e.app, e.version)
                        .to_ascii_lowercase()
                        .contains(f)
                })
            }) {
                println!(
                    "{:<6} {:<28} {:<32} {:<16} {}",
                    format!("{:?}", e.status).to_lowercase(),
                    e.vendor,
                    e.app,
                    e.version,
                    e.built.as_deref().unwrap_or("-")
                );
            }
            println!(
                "{} apps, {} versions",
                index.app_count(),
                index.entries.len()
            );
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
        Command::Features { intune, sccm } => {
            if let Some(v) = intune {
                settings.features.intune = matches!(v, OnOff::On);
            }
            if let Some(v) = sccm {
                settings.features.sccm = matches!(v, OnOff::On);
            }
            if intune.is_some() || sccm.is_some() {
                settings.save(&settings_dir)?;
            }
            println!(
                "intune: {}\nsccm:   {}",
                on_off(settings.features.intune),
                on_off(settings.features.sccm)
            );
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn company_cmd(cmd: CompanyCmd, settings: &mut Settings, dir: &Path) -> Result<()> {
    match cmd {
        CompanyCmd::Add { name, root } => {
            let root = std::path::absolute(&root)?;
            Company::init(&name, &root)?;
            settings.add_company(&name, &root)?;
            settings.save(dir)?;
            println!("added {name} at {}", root.display());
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
