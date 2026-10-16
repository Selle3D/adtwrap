//! PowerShell literals and command invocations.

use adtwrap_catalog::CatalogExt;
use adtwrap_types::{Catalog, ParamValue, ProcessToClose};

/// A single-quoted PowerShell string: nothing inside is expanded.
pub fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

pub fn literal(value: &ParamValue) -> String {
    match value {
        ParamValue::Bool(true) => "$true".into(),
        ParamValue::Bool(false) => "$false".into(),
        ParamValue::Int(i) => i.to_string(),
        ParamValue::Float(f) => f.to_string(),
        ParamValue::String(s) => quote(s),
        ParamValue::Array(items) => format!(
            "@({})",
            items.iter().map(literal).collect::<Vec<_>>().join(", ")
        ),
    }
}

pub fn int_array(values: &[i64]) -> String {
    format!(
        "@({})",
        values
            .iter()
            .map(i64::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    )
}

pub fn processes(list: &[ProcessToClose]) -> String {
    let items: Vec<String> = list
        .iter()
        .map(|p| match p.description() {
            None => quote(p.name()),
            Some(d) => format!(
                "@{{ Name = {}; Description = {} }}",
                quote(p.name()),
                quote(d)
            ),
        })
        .collect();
    format!("@({})", items.join(", "))
}

/// `Command -Name 'value' -Switch`. A parameter the catalog declares as a switch is
/// written bare when true and left out when false, since a switch takes no value.
pub fn invocation(catalog: &Catalog, command: &str, params: &[(String, ParamValue)]) -> String {
    let cmd = catalog.command(command);
    let name = cmd.map_or(command, |c| c.name.as_str());
    let mut out = name.to_string();
    for (key, value) in params {
        let info = cmd.and_then(|c| c.param(key));
        let key = info.map_or(key.as_str(), |p| p.name.as_str());
        if info.is_some_and(|p| p.is_switch()) {
            match value {
                ParamValue::Bool(false) => {}
                ParamValue::Bool(true) => out.push_str(&format!(" -{key}")),
                other => out.push_str(&format!(" -{key}:{}", literal(other))),
            }
        } else {
            out.push_str(&format!(" -{key} {}", literal(value)));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literals() {
        assert_eq!(quote("it's"), "'it''s'");
        assert_eq!(
            literal(&ParamValue::String("$env:Temp".into())),
            "'$env:Temp'"
        );
        assert_eq!(
            literal(&ParamValue::Array(vec!["/S".into(), ParamValue::Int(3)])),
            "@('/S', 3)"
        );
        assert_eq!(
            processes(&[
                ProcessToClose::Name("a".into()),
                ProcessToClose::Described {
                    name: "b".into(),
                    description: "B'".into()
                }
            ]),
            "@('a', @{ Name = 'b'; Description = 'B''' })"
        );
    }

    #[test]
    fn switches_render_bare() {
        let cat = adtwrap_catalog::get_or_latest("4.1.8");
        let params = vec![
            ("Action".to_string(), ParamValue::from("Install")),
            ("FilePath".to_string(), ParamValue::from("a.msi")),
            (
                "ExpandEnvironmentVariables".to_string(),
                ParamValue::Bool(true),
            ),
            ("DenyUserTermination".to_string(), ParamValue::Bool(false)),
        ];
        assert_eq!(
            invocation(cat, "start-adtmsiprocess", &params),
            "Start-ADTMsiProcess -Action 'Install' -FilePath 'a.msi' -ExpandEnvironmentVariables"
        );
    }
}
