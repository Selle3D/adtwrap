//! The functions a company adds in `PSAppDeployToolkit.Extensions.psm1`, read as catalog
//! commands, so they can be steps with a field per parameter, are checked like the
//! toolkit's own and are offered in the editors.
//!
//! The module is read as text and never run: a light reader of PowerShell that knows
//! strings, here-strings, comments and brackets, enough for the `function` / `param()`
//! shape extension functions are written in.

use adtwrap_types::{Catalog, CommandInfo, ParamInfo, ParameterSet, SetParameter};

/// Where a command read from a company's extension module says it comes from.
pub const ORIGIN: &str = "extensions";

/// The functions in an extension module, in file order. Functions defined inside another
/// function are helpers and are left out.
pub fn commands_in(text: &str) -> Vec<CommandInfo> {
    let tokens = lex(text);
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut help_before: Option<&str> = None;
    let mut i = 0;
    while i < tokens.len() {
        match &tokens[i] {
            Tok::Comment(c) if depth == 0 && c.starts_with("<#") => help_before = Some(c),
            Tok::Open('{') => depth += 1,
            Tok::Close('}') => depth = depth.saturating_sub(1),
            Tok::Word(w) if depth == 0 && w.eq_ignore_ascii_case("function") => {
                if let Some(Tok::Word(name)) = tokens.get(i + 1) {
                    let name = name.rsplit(':').next().unwrap_or(name).to_string();
                    if let Some((body, end)) = block(&tokens, i + 2, '{', '}') {
                        out.push(command(&name, body, help_before.take()));
                        i = end + 1;
                        continue;
                    }
                }
            }
            // Help belongs to the function right after it; a line comment between them
            // (a section rule, say) means it was about something else.
            Tok::Comment(_) if depth == 0 => help_before = None,
            Tok::Comment(_) => {}
            _ if depth == 0 => help_before = None,
            _ => {}
        }
        i += 1;
    }
    out
}

/// `base` with `extra` added after the toolkit's own commands. A function named like a
/// toolkit command is left out: the toolkit's is the one to describe.
pub fn with(base: &Catalog, extra: Vec<CommandInfo>) -> Catalog {
    let mut catalog = base.clone();
    for c in extra {
        let taken = catalog
            .commands
            .iter()
            .any(|have| have.name.eq_ignore_ascii_case(&c.name));
        if !taken {
            catalog.commands.push(c);
        }
    }
    catalog
}

fn command(name: &str, body: &[Tok], help_before: Option<&str>) -> CommandInfo {
    // Help may also be the first thing in the body, which is where PowerShell looks first.
    let help_inside = match body.first() {
        Some(Tok::Comment(c)) if c.starts_with("<#") => Some(c.as_str()),
        _ => None,
    };
    let help = Help::parse(help_inside.or(help_before).unwrap_or_default());
    let mut default_set = None;
    let mut params = Vec::new();
    let mut depth = 0usize;
    let mut i = 0;
    while i < body.len() {
        match &body[i] {
            Tok::Open(_) => depth += 1,
            Tok::Close(_) => depth = depth.saturating_sub(1),
            Tok::Word(w) if depth == 0 && w.eq_ignore_ascii_case("param") => {
                if let Some((list, _)) = block(body, i + 1, '(', ')') {
                    params = split_top(list, ',')
                        .into_iter()
                        .filter_map(Param::parse)
                        .collect();
                }
                break;
            }
            Tok::Word(w) if depth == 0 && w.eq_ignore_ascii_case("CmdletBinding") => {
                if let Some((args, _)) = block(body, i + 1, '(', ')') {
                    default_set = named_args(args)
                        .into_iter()
                        .find(|(k, _)| k.eq_ignore_ascii_case("DefaultParameterSetName"))
                        .and_then(|(_, v)| v);
                }
            }
            _ => {}
        }
        i += 1;
    }
    CommandInfo {
        name: name.to_string(),
        synopsis: help.synopsis.clone(),
        description: help.description.clone(),
        parameter_sets: sets(&params, default_set.as_deref()),
        parameters: params
            .iter()
            .map(|p| ParamInfo {
                name: p.name.clone(),
                ty: p.ty.clone(),
                is_array: p.is_array,
                aliases: p.aliases.clone(),
                validate_set: p.validate_set.clone(),
                help: help.parameter(&p.name),
            })
            .collect(),
        origin: Some(ORIGIN.into()),
    }
}

/// The parameter sets, as PowerShell forms them: a parameter without a set name is in all
/// of them.
fn sets(params: &[Param], default: Option<&str>) -> Vec<ParameterSet> {
    let mut names: Vec<String> = Vec::new();
    for p in params {
        for s in &p.sets {
            if !names.iter().any(|n| n.eq_ignore_ascii_case(s)) {
                names.push(s.clone());
            }
        }
    }
    if names.is_empty() {
        names.push("__AllParameterSets".into());
    }
    names
        .iter()
        .map(|set| ParameterSet {
            name: set.clone(),
            is_default: default.is_some_and(|d| d.eq_ignore_ascii_case(set)),
            parameters: params
                .iter()
                .filter(|p| p.sets.is_empty() || p.sets.iter().any(|s| s.eq_ignore_ascii_case(set)))
                .map(|p| SetParameter {
                    name: p.name.clone(),
                    mandatory: p.mandatory,
                    position: p.position,
                })
                .collect(),
        })
        .collect()
}

struct Param {
    name: String,
    ty: String,
    is_array: bool,
    mandatory: bool,
    position: Option<u32>,
    sets: Vec<String>,
    aliases: Vec<String>,
    validate_set: Option<Vec<String>>,
}

impl Param {
    /// One entry of a `param()` list: its attributes, its type and its variable.
    fn parse(tokens: &[Tok]) -> Option<Self> {
        // The parameter's own variable, not one in its attributes (`Mandatory = $true`).
        let mut depth = 0usize;
        let name = tokens.iter().find_map(|t| {
            match t {
                Tok::Open(_) => depth += 1,
                Tok::Close(_) => depth = depth.saturating_sub(1),
                Tok::Var(v) if depth == 0 => return Some(v.clone()),
                _ => {}
            }
            None
        })?;
        let mut p = Self {
            name,
            ty: "Object".into(),
            is_array: false,
            mandatory: false,
            position: None,
            sets: Vec::new(),
            aliases: Vec::new(),
            validate_set: None,
        };
        let mut i = 0;
        while i < tokens.len() {
            if matches!(tokens[i], Tok::Var(_)) {
                break;
            }
            let Some((inside, end)) = block(tokens, i, '[', ']') else {
                i += 1;
                continue;
            };
            i = end + 1;
            let Some(Tok::Word(first)) = inside.first() else {
                continue;
            };
            let args = match inside.get(1) {
                Some(Tok::Open('(')) => block(inside, 1, '(', ')').map(|(a, _)| a),
                _ => None,
            };
            match (first.to_ascii_lowercase().as_str(), args) {
                ("parameter", Some(args)) => {
                    let mut set = None;
                    for (key, value) in named_args(args) {
                        match key.to_ascii_lowercase().as_str() {
                            "mandatory" => {
                                p.mandatory =
                                    value.is_none_or(|v| !v.eq_ignore_ascii_case("false"));
                            }
                            "position" => p.position = value.and_then(|v| v.parse().ok()),
                            "parametersetname" => set = value,
                            _ => {}
                        }
                    }
                    if let Some(set) = set {
                        p.sets.push(set);
                    }
                }
                ("parameter", None) => {}
                ("validateset", Some(args)) => p.validate_set = Some(strings(args)),
                ("alias", Some(args)) => p.aliases = strings(args),
                (_, Some(_)) => {}
                (_, None) => {
                    // A type: `[string]`, `[string[]]`, `[System.IO.FileInfo]`.
                    p.is_array = inside
                        .windows(2)
                        .any(|w| matches!(w, [Tok::Open('['), Tok::Close(']')]));
                    p.ty = type_name(first, p.is_array);
                }
            }
        }
        Some(p)
    }
}

/// The catalog's name for a PowerShell type.
fn type_name(written: &str, array: bool) -> String {
    let short = written.rsplit('.').next().unwrap_or(written);
    let base = match short.to_ascii_lowercase().as_str() {
        "switch" | "switchparameter" => return "switch".into(),
        "string" => "String",
        "int" | "int32" => "Int32",
        "long" | "int64" => "Int64",
        "uint32" => "UInt32",
        "uint64" => "UInt64",
        "int16" => "Int16",
        "byte" => "Byte",
        "bool" | "boolean" => "Boolean",
        "double" => "Double",
        "hashtable" => "Hashtable",
        "scriptblock" => "ScriptBlock",
        "psobject" | "object" => "Object",
        _ => short,
    };
    if array {
        format!("{base}[]")
    } else {
        base.to_string()
    }
}

/// `Key = value` and bare `Key` pairs of an attribute's arguments.
fn named_args(tokens: &[Tok]) -> Vec<(String, Option<String>)> {
    split_top(tokens, ',')
        .into_iter()
        .filter_map(|part| {
            let Tok::Word(key) = part.first()? else {
                return None;
            };
            let value = match part.get(1) {
                Some(Tok::Punct('=')) => part.get(2).map(|t| match t {
                    Tok::Var(v) => v.clone(),
                    Tok::Str(s) | Tok::Word(s) => s.clone(),
                    _ => String::new(),
                }),
                _ => None,
            };
            Some((key.clone(), value))
        })
        .collect()
}

fn strings(tokens: &[Tok]) -> Vec<String> {
    tokens
        .iter()
        .filter_map(|t| match t {
            Tok::Str(s) | Tok::Word(s) => Some(s.clone()),
            _ => None,
        })
        .collect()
}

/// The tokens between the bracket at `start` (which must be `open`) and its match, and
/// the index of the match.
fn block(tokens: &[Tok], start: usize, open: char, close: char) -> Option<(&[Tok], usize)> {
    if tokens.get(start) != Some(&Tok::Open(open)) {
        return None;
    }
    let mut depth = 0usize;
    for (i, t) in tokens.iter().enumerate().skip(start) {
        match t {
            Tok::Open(_) => depth += 1,
            Tok::Close(c) => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return (*c == close).then(|| (&tokens[start + 1..i], i));
                }
            }
            _ => {}
        }
    }
    None
}

/// `tokens` split at `sep` where no bracket is open.
fn split_top(tokens: &[Tok], sep: char) -> Vec<&[Tok]> {
    let mut out = Vec::new();
    let (mut depth, mut from) = (0usize, 0);
    for (i, t) in tokens.iter().enumerate() {
        match t {
            Tok::Open(_) => depth += 1,
            Tok::Close(_) => depth = depth.saturating_sub(1),
            Tok::Punct(c) if *c == sep && depth == 0 => {
                out.push(&tokens[from..i]);
                from = i + 1;
            }
            _ => {}
        }
    }
    out.push(&tokens[from..]);
    out.retain(|p| !p.is_empty());
    out
}

/// What comment-based help says: the synopsis, the description and each parameter.
#[derive(Default)]
struct Help {
    synopsis: Option<String>,
    description: Option<String>,
    parameters: Vec<(String, String)>,
}

impl Help {
    fn parse(comment: &str) -> Self {
        let body = comment.trim_start_matches("<#").trim_end_matches("#>");
        let mut help = Self::default();
        let mut section: Option<(String, Option<String>)> = None;
        let mut text = String::new();
        let finish =
            |section: &Option<(String, Option<String>)>, text: &mut String, help: &mut Self| {
                let t = text.trim().to_string();
                text.clear();
                if t.is_empty() {
                    return;
                }
                match section {
                    Some((k, _)) if k == "SYNOPSIS" => help.synopsis = Some(t),
                    Some((k, _)) if k == "DESCRIPTION" => help.description = Some(t),
                    Some((k, Some(name))) if k == "PARAMETER" => {
                        help.parameters.push((name.clone(), t))
                    }
                    _ => {}
                }
            };
        for line in body.lines() {
            let trimmed = line.trim();
            if let Some(keyword) = trimmed.strip_prefix('.') {
                let mut words = keyword.split_whitespace();
                let key = words.next().unwrap_or_default().to_ascii_uppercase();
                if key.chars().all(|c| c.is_ascii_alphabetic()) && !key.is_empty() {
                    finish(&section, &mut text, &mut help);
                    section = Some((key, words.next().map(str::to_string)));
                    continue;
                }
            }
            if section.is_some() {
                if !text.is_empty() {
                    text.push(if trimmed.is_empty() { '\n' } else { ' ' });
                }
                text.push_str(trimmed);
            }
        }
        finish(&section, &mut text, &mut help);
        help
    }

    fn parameter(&self, name: &str) -> Option<String> {
        self.parameters
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, t)| t.clone())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Tok {
    Word(String),
    /// A variable, without its `$`.
    Var(String),
    /// A string's value, quotes and escapes taken off.
    Str(String),
    Comment(String),
    Open(char),
    Close(char),
    Punct(char),
}

fn lex(text: &str) -> Vec<Tok> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    let at = |i: usize| chars.get(i).copied().unwrap_or('\0');
    while i < chars.len() {
        let c = chars[i];
        match c {
            _ if c.is_whitespace() => i += 1,
            '<' if at(i + 1) == '#' => {
                let start = i;
                i += 2;
                while i < chars.len() && !(chars[i] == '#' && at(i + 1) == '>') {
                    i += 1;
                }
                i = (i + 2).min(chars.len());
                out.push(Tok::Comment(chars[start..i].iter().collect()));
            }
            '#' => {
                let start = i;
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
                out.push(Tok::Comment(chars[start..i].iter().collect()));
            }
            '@' if matches!(at(i + 1), '\'' | '"') && matches!(at(i + 2), '\n' | '\r') => {
                // A here-string ends with its quote and `@` at the start of a line.
                let quote = at(i + 1);
                i += 2;
                let start = i;
                while i < chars.len() {
                    if chars[i] == '\n' {
                        let mut j = i + 1;
                        while matches!(at(j), ' ' | '\t') {
                            j += 1;
                        }
                        if at(j) == quote && at(j + 1) == '@' {
                            out.push(Tok::Str(
                                chars[start..i]
                                    .iter()
                                    .collect::<String>()
                                    .trim()
                                    .to_string(),
                            ));
                            i = j + 2;
                            break;
                        }
                    }
                    i += 1;
                }
            }
            '\'' => {
                let mut s = String::new();
                i += 1;
                while i < chars.len() {
                    if chars[i] == '\'' {
                        if at(i + 1) == '\'' {
                            s.push('\'');
                            i += 2;
                            continue;
                        }
                        i += 1;
                        break;
                    }
                    s.push(chars[i]);
                    i += 1;
                }
                out.push(Tok::Str(s));
            }
            '"' => {
                let mut s = String::new();
                i += 1;
                while i < chars.len() {
                    match chars[i] {
                        '`' => {
                            s.push(at(i + 1));
                            i += 2;
                        }
                        '"' if at(i + 1) == '"' => {
                            s.push('"');
                            i += 2;
                        }
                        '"' => {
                            i += 1;
                            break;
                        }
                        other => {
                            s.push(other);
                            i += 1;
                        }
                    }
                }
                out.push(Tok::Str(s));
            }
            '$' => {
                let start = i + 1;
                i += 1;
                if at(i) == '{' {
                    while i < chars.len() && chars[i] != '}' {
                        i += 1;
                    }
                    out.push(Tok::Var(chars[start + 1..i].iter().collect()));
                    i += 1;
                } else {
                    while i < chars.len()
                        && (chars[i].is_alphanumeric() || matches!(chars[i], '_' | ':'))
                    {
                        i += 1;
                    }
                    out.push(Tok::Var(chars[start..i].iter().collect()));
                }
            }
            '(' | '[' | '{' => {
                out.push(Tok::Open(c));
                i += 1;
            }
            ')' | ']' | '}' => {
                out.push(Tok::Close(c));
                i += 1;
            }
            _ if c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | ':') => {
                let start = i;
                while i < chars.len()
                    && (chars[i].is_alphanumeric() || matches!(chars[i], '_' | '-' | '.' | ':'))
                {
                    i += 1;
                }
                out.push(Tok::Word(chars[start..i].iter().collect()));
            }
            _ => {
                out.push(Tok::Punct(c));
                i += 1;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const MODULE: &str = r#"
<#
.SYNOPSIS
    PSAppDeployToolkit.Extensions - Company functions.
#>

##*===============================================
##* MARK: FUNCTION LISTINGS
##*===============================================

function New-ADTExampleFunction
{
    <#
    .SYNOPSIS
        Basis for a new PSAppDeployToolkit extension function.

    .DESCRIPTION
        This function serves as the basis for a new PSAppDeployToolkit extension function.
    #>

    [CmdletBinding()]
    param
    (
    )

    begin { }
}

<#
.SYNOPSIS
    Sets the company's tag in the registry.
.PARAMETER Name
    The tag's name; it goes under HKLM\SOFTWARE\Contoso.
.PARAMETER Value
    What it is set to.
.PARAMETER Kind
    Release or test.
#>
function Set-ContosoTag
{
    [CmdletBinding(DefaultParameterSetName = 'Plain')]
    param
    (
        [Parameter(Mandatory = $true, Position = 0)]
        [ValidateNotNullOrEmpty()]
        [System.String]$Name,

        [Parameter(Mandatory = $false)]
        [Alias('Data')]
        [string[]]$Value = @('a, b', "c)"),

        [Parameter()]
        [ValidateSet('Release', 'Test')]
        [string]$Kind = 'Release',

        [Parameter(Mandatory, ParameterSetName = 'Wait')]
        [switch]$Wait,

        [int]$Retries
    )

    function Write-Helper { param($Text) }
    $here = @'
function Not-AFunction { param([string]$X) }
'@
    # function Commented-Out { }
    Write-Helper -Text "} unbalanced in a string {"
}

function global:Get-ContosoThing { param([bool]$Quick) }
"#;

    #[test]
    fn functions_and_their_parameters_are_read() {
        let cmds = commands_in(MODULE);
        let names: Vec<&str> = cmds.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "New-ADTExampleFunction",
                "Set-ContosoTag",
                "Get-ContosoThing"
            ]
        );

        let example = &cmds[0];
        assert!(example.parameters.is_empty());
        assert_eq!(
            example.synopsis.as_deref(),
            Some("Basis for a new PSAppDeployToolkit extension function.")
        );

        let tag = &cmds[1];
        assert_eq!(tag.origin.as_deref(), Some(ORIGIN));
        assert_eq!(
            tag.synopsis.as_deref(),
            Some("Sets the company's tag in the registry.")
        );
        let p = |n: &str| tag.param(n).unwrap();
        assert_eq!(
            (p("Name").ty.as_str(), p("Name").is_array),
            ("String", false)
        );
        assert_eq!(
            p("Name").help.as_deref(),
            Some(r"The tag's name; it goes under HKLM\SOFTWARE\Contoso.")
        );
        assert_eq!(
            (p("Value").ty.as_str(), p("Value").is_array),
            ("String[]", true)
        );
        assert_eq!(tag.param("Data").unwrap().name, "Value");
        assert_eq!(
            p("Kind").validate_set.as_deref(),
            Some(&["Release".to_string(), "Test".to_string()][..])
        );
        assert!(p("Wait").is_switch());
        assert_eq!(p("Retries").ty, "Int32");

        // Name is mandatory everywhere, Wait only in its own set.
        let set = |n: &str| tag.parameter_sets.iter().find(|s| s.name == n).unwrap();
        assert!(!set("Wait").is_default);
        assert!(
            set("Wait")
                .parameters
                .iter()
                .any(|x| x.name == "Wait" && x.mandatory)
        );
        assert!(
            set("Wait")
                .parameters
                .iter()
                .any(|x| x.name == "Name" && x.mandatory)
        );
        assert_eq!(
            set("Wait")
                .parameters
                .iter()
                .find(|x| x.name == "Name")
                .unwrap()
                .position,
            Some(0)
        );

        assert_eq!(cmds[2].param("Quick").unwrap().ty, "Boolean");
    }

    #[test]
    fn the_toolkit_wins_a_name_clash() {
        let base = crate::get_or_latest(crate::LATEST);
        let mut clash = commands_in("function Start-ADTProcess { param([string]$X) }");
        clash.extend(commands_in(
            "function Set-ContosoTag { param([string]$Name) }",
        ));
        let merged = with(base, clash);
        assert_eq!(merged.commands.len(), base.commands.len() + 1);
        use crate::CatalogExt;
        assert!(merged.command("Start-ADTProcess").unwrap().origin.is_none());
        assert!(merged.command("set-contosotag").is_some());
    }

    #[test]
    fn nothing_is_read_from_text_that_is_not_powershell() {
        assert!(commands_in("").is_empty());
        assert!(commands_in("function").is_empty());
        assert!(commands_in("function Broken { param(").is_empty());
        assert!(commands_in("<# never closed").is_empty());
    }
}
