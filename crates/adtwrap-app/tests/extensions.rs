//! A company's own toolkit functions: offered as steps, checked like the toolkit's, written
//! into the script, and in every release built from the company folder.

use adtwrap_types::{Action, App, ParamValue, Phase, Project, Severity};
use adtwrap_workspace::{Company, Settings};

const MODULE: &str = r#"
function Set-ContosoTag
{
    <#
    .SYNOPSIS
        Sets the company's tag.
    .PARAMETER Name
        The tag.
    #>
    [CmdletBinding()]
    param
    (
        [Parameter(Mandatory = $true)]
        [string]$Name,
        [switch]$Machine
    )
}
"#;

fn company(dir: &std::path::Path) -> Company {
    let c = Company::init("Contoso", dir).unwrap();
    let module = c.extensions_module(None).unwrap();
    std::fs::create_dir_all(module.parent().unwrap()).unwrap();
    std::fs::write(&module, MODULE).unwrap();
    c
}

fn tag_step(params: &[(&str, ParamValue)]) -> Action {
    let mut a = Action::command(Phase::Main, "Set-ContosoTag", "Tag it");
    for (k, v) in params {
        a.params.insert((*k).into(), v.clone());
    }
    a
}

#[test]
fn a_company_function_is_a_step_like_the_toolkits() {
    let dir = tempfile::tempdir().unwrap();
    let c = company(dir.path());
    let settings = Settings::default();
    let mut project = Project::new(App::new("Contoso", "Widget", "1.0"));

    let catalog = adtwrap_app::catalog_for(&settings, &c, Some(&project));
    use adtwrap_catalog::CatalogExt;
    let cmd = catalog.command("Set-ContosoTag").unwrap();
    assert_eq!(cmd.synopsis.as_deref(), Some("Sets the company's tag."));
    assert!(cmd.param("Machine").unwrap().is_switch());

    // Checked as a toolkit command is: the mandatory parameter is asked for.
    project.install.push(tag_step(&[]));
    let errors_or_warnings = |p: &Project| {
        adtwrap_core::validate::validate(p, &catalog, dir.path(), &[])
            .into_iter()
            .filter(|d| d.location.starts_with("install"))
            .map(|d| (d.severity, d.message))
            .collect::<Vec<_>>()
    };
    let found = errors_or_warnings(&project);
    assert!(
        found
            .iter()
            .any(|(s, m)| *s == Severity::Warning && m.contains("`-Name`")),
        "{found:?}"
    );
    project.install[0] = tag_step(&[
        ("Name", ParamValue::String("Pilot".into())),
        ("Machine", ParamValue::Bool(true)),
    ]);
    assert_eq!(errors_or_warnings(&project), []);

    // Without the module the same step is not a command any more.
    let bare = adtwrap_catalog::get_or_latest(adtwrap_catalog::LATEST);
    assert!(
        adtwrap_core::validate::validate(&project, bare, dir.path(), &[])
            .iter()
            .any(|d| d.severity == Severity::Error && d.message.contains("Set-ContosoTag"))
    );

    // And it is written into the script with its parameters.
    let skeleton =
        include_str!("../../adtwrap-gen/tests/fixtures/psadt-4.1.8-Invoke-AppDeployToolkit.ps1");
    let script = adtwrap_gen::script::render(
        skeleton,
        &project,
        &catalog,
        &adtwrap_gen::script::ScriptOptions {
            date: "2026-11-17",
            generator: "t",
        },
    )
    .unwrap();
    let line = script
        .text
        .lines()
        .find(|l| l.contains("Set-ContosoTag"))
        .unwrap_or_default();
    assert!(
        line.contains("-Name 'Pilot'") && line.contains("-Machine"),
        "{line}"
    );
}

#[test]
fn a_templates_own_module_is_the_one_its_packages_get() {
    let dir = tempfile::tempdir().unwrap();
    let c = company(dir.path());
    std::fs::create_dir_all(c.templates_dir().join("quiet")).unwrap();
    let own = c.extensions_module(Some("quiet")).unwrap();
    std::fs::create_dir_all(own.parent().unwrap()).unwrap();
    std::fs::write(&own, "function Set-QuietTag { param([string]$Name) }").unwrap();

    let settings = Settings::default();
    let mut project = Project::new(App::new("Contoso", "Widget", "1.0"));
    use adtwrap_catalog::CatalogExt;
    let company_wide = adtwrap_app::catalog_for(&settings, &c, Some(&project));
    assert!(company_wide.command("Set-ContosoTag").is_some());
    assert!(company_wide.command("Set-QuietTag").is_none());

    project.template = Some("quiet".into());
    let quiet = adtwrap_app::catalog_for(&settings, &c, Some(&project));
    assert!(quiet.command("Set-QuietTag").is_some());
    assert!(quiet.command("Set-ContosoTag").is_none());
}
