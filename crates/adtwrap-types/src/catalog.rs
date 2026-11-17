//! The shape of `catalog/psadt-<version>.json`, written by `tools/Export-PsadtCatalog.ps1`.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Catalog {
    pub schema: u32,
    pub module: String,
    pub version: String,
    pub commands: Vec<CommandInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommandInfo {
    pub name: String,
    #[serde(default)]
    pub synopsis: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub parameter_sets: Vec<ParameterSet>,
    #[serde(default)]
    pub parameters: Vec<ParamInfo>,
    /// Where the command comes from when it is not the toolkit's own: `extensions` for a
    /// function in the company's `PSAppDeployToolkit.Extensions` module.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParameterSet {
    pub name: String,
    pub is_default: bool,
    #[serde(default)]
    pub parameters: Vec<SetParameter>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetParameter {
    pub name: String,
    pub mandatory: bool,
    #[serde(default)]
    pub position: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParamInfo {
    pub name: String,
    /// `switch` for a switch parameter, otherwise the .NET type name (`String`, `Int32[]`, ...).
    #[serde(rename = "type")]
    pub ty: String,
    #[serde(default)]
    pub is_array: bool,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub validate_set: Option<Vec<String>>,
    #[serde(default)]
    pub help: Option<String>,
}

impl ParamInfo {
    pub fn is_switch(&self) -> bool {
        self.ty == "switch"
    }

    pub fn is_bool(&self) -> bool {
        self.ty == "Boolean"
    }

    pub fn is_integer(&self) -> bool {
        matches!(
            self.ty.trim_end_matches("[]"),
            "Int32" | "Int64" | "UInt32" | "UInt64" | "Int16" | "Byte"
        )
    }
}

impl CommandInfo {
    pub fn param(&self, name: &str) -> Option<&ParamInfo> {
        self.parameters.iter().find(|p| {
            p.name.eq_ignore_ascii_case(name)
                || p.aliases.iter().any(|a| a.eq_ignore_ascii_case(name))
        })
    }

    /// The parameter set PowerShell would pick when nothing else decides.
    pub fn default_set(&self) -> Option<&ParameterSet> {
        self.parameter_sets
            .iter()
            .find(|s| s.is_default)
            .or_else(|| self.parameter_sets.first())
    }
}
