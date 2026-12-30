//! Checks of an MSI step that need the package's files: what its transforms do.

use std::path::Path;

use adtwrap_types::{Action, DetectionRule, Diagnostic, ParamValue, Project};

/// Validation, plus the checks that read the package's files.
pub fn validate_all(
    project: &Project,
    catalog: &adtwrap_types::Catalog,
    root: &Path,
    package_files: &[String],
) -> Vec<Diagnostic> {
    let mut out = adtwrap_core::validate::validate(project, catalog, root, package_files);
    out.extend(transform_checks(project, root));
    out.extend(crate::prereq::checks(project, root));
    out.extend(crate::msix_deps::checks(project, root, package_files));
    out
}

/// A transform that gives the product another ProductCode installs a product the package's
/// MSI detection, uninstall and repair by the MSI's own code do not find.
pub fn transform_checks(project: &Project, root: &Path) -> Vec<Diagnostic> {
    let files = root.join(adtwrap_core::FILES_DIR);
    let mut out = Vec::new();
    for (i, a) in project.install.iter().enumerate() {
        if !a.enabled || !is_msi(a) {
            continue;
        }
        let Some((key, value)) = a
            .params
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case("Transforms"))
        else {
            continue;
        };
        let names: Vec<&str> = match value {
            ParamValue::String(s) => vec![s.as_str()],
            ParamValue::Array(items) => items.iter().filter_map(ParamValue::as_str).collect(),
            _ => Vec::new(),
        };
        let at = format!("install[{i}].params.{key}");
        for name in names {
            // Paths with variables or folders are not the package's; validation says so.
            if name.is_empty() || name.contains(['$', ':', '\\', '/', '%']) {
                continue;
            }
            let path = files.join(name);
            if !path.is_file() {
                continue;
            }
            match adtwrap_inspect::read_transform(&path) {
                Ok(t) if t.changes_product_code() => {
                    let still = uses_code(project, &t.from_product_code);
                    out.push(Diagnostic::warning(
                        &at,
                        format!(
                            "{name} changes the ProductCode from {} to {}{}",
                            t.from_product_code,
                            t.to_product_code,
                            if still.is_empty() {
                                String::new()
                            } else {
                                format!(
                                    "; {} still use{} the old one",
                                    still.join(", "),
                                    if still.len() == 1 { "s" } else { "" }
                                )
                            }
                        ),
                    ));
                }
                Ok(_) => {}
                Err(e) => out.push(Diagnostic::warning(
                    &at,
                    format!("{name} could not be read as a transform: {e}"),
                )),
            }
        }
    }
    out
}

fn is_msi(a: &Action) -> bool {
    a.command
        .as_deref()
        .is_some_and(|c| c.eq_ignore_ascii_case("Start-ADTMsiProcess"))
}

/// Which parts of the package name the product by `code`.
fn uses_code(project: &Project, code: &str) -> Vec<&'static str> {
    let same = |v: &ParamValue| v.as_str().is_some_and(|s| s.eq_ignore_ascii_case(code));
    let by_code = |list: &[Action]| {
        list.iter().any(|a| {
            is_msi(a)
                && a.params
                    .iter()
                    .any(|(n, v)| n.eq_ignore_ascii_case("ProductCode") && same(v))
        })
    };
    let mut out = Vec::new();
    if project
        .detection
        .iter()
        .chain(project.variants.iter().flat_map(|v| v.detection.iter()))
        .any(|r| {
            matches!(r, DetectionRule::Msi { product_code, .. } if product_code.eq_ignore_ascii_case(code))
        })
    {
        out.push("detection");
    }
    if by_code(&project.uninstall) {
        out.push("uninstall");
    }
    if by_code(&project.repair) {
        out.push("repair");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use adtwrap_types::{App, Phase, VersionOp};

    #[test]
    fn unreadable_and_missing_transforms() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("Files")).unwrap();
        std::fs::write(dir.path().join("Files").join("bad.mst"), b"not a transform").unwrap();
        let mut p = Project::new(App::new("V", "N", "1"));
        p.install.push(
            Action::command(Phase::Main, "Start-ADTMsiProcess", "x")
                .with("Action", "Install")
                .with("FilePath", "a.msi")
                .with(
                    "Transforms",
                    ParamValue::Array(vec!["bad.mst".into(), "missing.mst".into()]),
                ),
        );
        let d = transform_checks(&p, dir.path());
        assert_eq!(d.len(), 1, "{d:?}");
        assert_eq!(d[0].location, "install[0].params.Transforms");
        assert!(d[0].message.contains("bad.mst could not be read"));
    }

    #[test]
    fn parts_that_use_the_old_code() {
        let code = "{23170F69-40C1-2702-2409-000001000000}";
        let mut p = Project::new(App::new("V", "N", "1"));
        assert!(uses_code(&p, code).is_empty());
        p.detection.push(DetectionRule::Msi {
            product_code: code.to_lowercase(),
            version: None,
            op: VersionOp::GreaterThanOrEqual,
        });
        p.uninstall.push(
            Action::command(Phase::Main, "Start-ADTMsiProcess", "x")
                .with("Action", "Uninstall")
                .with("ProductCode", code),
        );
        assert_eq!(uses_code(&p, code), ["detection", "uninstall"]);
    }
}
