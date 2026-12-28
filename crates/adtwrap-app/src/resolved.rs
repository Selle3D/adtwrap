//! What the dependencies a project names by package (`Vendor\Runtime`) are in each tool. That
//! is read from the other packages' folders, which every packager can write in. So the build
//! puts it in the manifest, where an approval covers it, and where the company requires
//! approvals a publish uses that and stops when the folders say something else by then.

use std::collections::BTreeMap;

use adtwrap_types::Project;
use adtwrap_workspace::{Company, PackagePath, Settings};
use serde::{Deserialize, Serialize};

use crate::publish::BuiltManifest;
use crate::{Error, Result};

/// An app in Intune: its id, and what it is called there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct IntuneApp {
    pub app_id: String,
    pub name: String,
}

/// What one package is in the tools; nothing where it is not there.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Target {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intune: Option<IntuneApp>,
    /// The application's name in Configuration Manager.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configmgr: Option<String>,
}

/// By the package as the project names it.
pub(crate) type Targets = BTreeMap<String, Target>;

/// What the packages `project` depends on are, as the company's folders say now.
pub(crate) fn now(
    settings: &Settings,
    company: &Company,
    package: &PackagePath,
    project: &Project,
) -> Targets {
    let mut out = Targets::new();
    for d in project.intune_delivery().dependencies {
        let by_id = d.app_id.as_deref().is_some_and(|i| !i.trim().is_empty());
        if let (false, Some(named)) = (by_id, d.package) {
            out.entry(named.trim().to_string()).or_default().intune =
                crate::intune::published_app(company, package, &named).ok();
        }
    }
    for d in &project.dependencies {
        if let (None, Some(named)) = (d.configmgr_application(), d.package()) {
            out.entry(named.clone()).or_default().configmgr =
                crate::publish::configmgr_application(settings, company, &named);
        }
    }
    out
}

/// What the build's manifest says they are.
pub(crate) fn built(manifest: &BuiltManifest) -> Result<Targets> {
    #[derive(Deserialize)]
    struct Built {
        dependencies: Option<Targets>,
    }
    serde_json::from_str::<Built>(&manifest.text)
        .ok()
        .and_then(|b| b.dependencies)
        .ok_or_else(|| {
            Error::Other(format!(
                "{} was written by an earlier adtwrap, without what the dependencies are. Build the package again first.",
                manifest.path.display()
            ))
        })
}

/// What a publish is to. The names in the other are not compared: it may be one the
/// packager who built does not use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tool {
    Intune,
    ConfigMgr,
}

/// What the build says, when the company's folders still say the same for `tool`.
pub(crate) fn checked(
    settings: &Settings,
    company: &Company,
    package: &PackagePath,
    project: &Project,
    manifest: &BuiltManifest,
    tool: Tool,
) -> Result<Targets> {
    let built = built(manifest)?;
    let now = now(settings, company, package, project);
    let differs = built.keys().chain(now.keys()).find(|k| {
        let (b, n) = (built.get(*k), now.get(*k));
        match tool {
            Tool::Intune => b.and_then(|t| t.intune.as_ref()) != n.and_then(|t| t.intune.as_ref()),
            Tool::ConfigMgr => {
                b.and_then(|t| t.configmgr.as_ref()) != n.and_then(|t| t.configmgr.as_ref())
            }
        }
    });
    match differs {
        None => Ok(built),
        Some(named) => Err(Error::Other(format!(
            "The dependency \"{named}\" is another application now than when the package was built, or was published since. Build the package again first, and have it approved."
        ))),
    }
}

/// One line for each, for whoever reviews the build.
pub(crate) fn lines(targets: &Targets) -> Vec<String> {
    let mut out = Vec::new();
    for (named, t) in targets {
        let intune = t
            .intune
            .as_ref()
            .map(|a| format!("Intune app \"{}\" ({})", a.name, a.app_id));
        let configmgr = t
            .configmgr
            .as_ref()
            .map(|a| format!("Configuration Manager application \"{a}\""));
        let is: Vec<String> = [intune, configmgr].into_iter().flatten().collect();
        out.push(if is.is_empty() {
            format!("Depends on {named}, which was published nowhere when the package was built")
        } else {
            format!("Depends on {named}: {}", is.join(", "))
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use adtwrap_types::{App, Dependency};
    use adtwrap_workspace::index::{Published, record_published};

    /// A dependency's folder, which any packager can write in, says something else after the
    /// build: the publish stops, and what is sent is what the build says.
    #[test]
    fn a_dependency_is_what_it_was_when_built() {
        let tmp = tempfile::tempdir().unwrap();
        let company = Company::init("Contoso", &tmp.path().join("Contoso")).unwrap();
        let settings = Settings::default();
        let at = |app: &str| PackagePath::new(&company.root, "V", app, "1.0").unwrap();
        for app in ["App", "Runtime"] {
            at(app)
                .create(Project::new(App::new("V", app, "1.0")), "")
                .unwrap();
        }
        let published = |id: &str| {
            record_published(
                &at("Runtime"),
                Published {
                    to: crate::intune::INTUNE.into(),
                    id: Some(id.into()),
                    when: "2026-12-28".into(),
                    by: "A".into(),
                },
            )
            .unwrap()
        };
        const GOOD: &str = "00000000-0000-0000-0000-000000000001";
        published(GOOD);
        let mut project = Project::new(App::new("V", "App", "1.0"));
        project.dependencies.push(Dependency {
            package: Some(r"V\Runtime".into()),
            ..Default::default()
        });
        let targets = now(&settings, &company, &at("App"), &project);
        let manifest = BuiltManifest {
            path: "adtwrap-manifest.json".into(),
            text: serde_json::json!({ "dependencies": targets }).to_string(),
        };
        let check = |tool| checked(&settings, &company, &at("App"), &project, &manifest, tool);
        let ok = check(Tool::Intune).unwrap();
        let app = ok[r"V\Runtime"].intune.clone().unwrap();
        assert_eq!(
            (app.app_id.as_str(), app.name.as_str()),
            (GOOD, "V Runtime")
        );
        assert!(lines(&ok)[0].contains(GOOD), "{:?}", lines(&ok));

        // Another Intune app: only the Intune publish minds.
        published("00000000-0000-0000-0000-000000000666");
        let err = check(Tool::Intune).unwrap_err().to_string();
        assert!(err.contains("another application now"), "{err}");
        check(Tool::ConfigMgr).unwrap();

        // Another application in Configuration Manager.
        let at_runtime = at("Runtime").project();
        let mut other = adtwrap_core::ProjectDir::open(&at_runtime).unwrap().project;
        other.app.name = "Other".into();
        crate::save_project(&at_runtime, &other).unwrap();
        assert!(check(Tool::ConfigMgr).is_err());

        // A build from before this was recorded.
        let old = BuiltManifest {
            path: manifest.path.clone(),
            text: "{}".into(),
        };
        let err = built(&old).unwrap_err().to_string();
        assert!(err.contains("earlier adtwrap"), "{err}");
    }
}
