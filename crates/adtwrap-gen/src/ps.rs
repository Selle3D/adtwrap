//! PowerShell literals and command invocations.

use adtwrap_catalog::CatalogExt;
use adtwrap_types::{Catalog, ParamValue, ProcessToClose};

/// The characters that end a single-quoted PowerShell string. Besides `'`, the tokenizer
/// takes the typographic single quotes, so a name such as `McDonald’s` would otherwise
/// close the string and run whatever follows.
const SINGLE_QUOTES: [char; 5] = ['\'', '\u{2018}', '\u{2019}', '\u{201A}', '\u{201B}'];

/// A single-quoted PowerShell string: nothing inside is expanded. Every quote character
/// is doubled, which PowerShell reads as that one character.
pub fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    for c in s.chars() {
        if SINGLE_QUOTES.contains(&c) {
            out.push(c);
        }
        out.push(c);
    }
    out.push('\'');
    out
}

/// Text for a comment: on one line, and unable to close a `<# … #>` block or open one.
pub fn comment(s: &str) -> String {
    let mut out: String = s
        .chars()
        .map(|c| match c {
            '\r' | '\n' | '\u{85}' | '\u{2028}' | '\u{2029}' => ' ',
            c => c,
        })
        .collect();
    // Removing one can join the halves of another, as in `<<##`.
    while out.contains("<#") || out.contains("#>") {
        out = out.replace("<#", "").replace("#>", "");
    }
    out
}

/// Every physical line of `text` behind `prefix`, so a value with a line break in it
/// cannot end a comment early. PowerShell ends a line at CR, LF or CRLF.
pub fn comment_lines<'a>(text: &'a str, prefix: &'a str) -> impl Iterator<Item = String> + 'a {
    text.split("\r\n")
        .flat_map(|l| l.split(['\r', '\n']))
        .map(move |l| format!("{prefix}{l}"))
}

/// A UTF-8 byte order mark. Windows PowerShell 5.1 reads a script without one in the ANSI
/// code page, where the bytes of a character such as `ё` (D1 91) become `‘` and close a
/// string. Scripts written from scratch start with one; the toolkit's own template has one.
pub const BOM: char = '\u{feff}';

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

/// What Windows PowerShell's parser makes of a generated script, for tests.
#[cfg(test)]
pub(crate) mod parsed {
    #[derive(Debug, serde::Deserialize)]
    #[serde(rename_all = "PascalCase")]
    pub struct Parsed {
        pub errors: Vec<String>,
        /// The value of every string literal.
        pub strings: Vec<String>,
        /// The name of every command the script runs.
        pub commands: Vec<String>,
    }

    /// Writes `text` exactly as given to a file and parses it the way it runs, so the file
    /// has to carry its own BOM. `None` off Windows.
    pub fn parse(text: &str) -> Option<Parsed> {
        if !cfg!(windows) {
            return None;
        }
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("script.ps1");
        let result = dir.path().join("result.json");
        std::fs::write(&script, text).unwrap();
        let check = format!(
            "$e = $null; $ast = [System.Management.Automation.Language.Parser]::ParseFile('{}', [ref]$null, [ref]$e)
            $r = [ordered]@{{
                Errors = @($e | ForEach-Object {{ $_.ToString() }})
                Strings = @($ast.FindAll({{ $args[0] -is [System.Management.Automation.Language.StringConstantExpressionAst] -and $args[0].StringConstantType -ne 'BareWord' }}, $true) | ForEach-Object {{ $_.Value }})
                Commands = @($ast.FindAll({{ $args[0] -is [System.Management.Automation.Language.CommandAst] }}, $true) | ForEach-Object {{ $_.GetCommandName() }} | Where-Object {{ $_ }})
            }}
            [System.IO.File]::WriteAllText('{}', (ConvertTo-Json $r -Depth 3), [System.Text.UTF8Encoding]::new($false))",
            script.display(),
            result.display()
        );
        let out = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", &check])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        Some(serde_json::from_str(&std::fs::read_to_string(result).unwrap()).unwrap())
    }
}

#[cfg(test)]
mod tests {
    use super::parsed::parse;
    use super::*;

    /// Names that would run code if a quote character ended the string early.
    const HOSTILE: [&str; 6] = [
        "McDonald’s",
        "X’;iex('calc');’",
        "X‘;iex('calc');‘",
        "X‚;iex('calc');‚",
        "X‛;iex('calc');‛",
        "X';iex('calc');'",
    ];

    #[test]
    fn every_single_quote_is_doubled() {
        for q in SINGLE_QUOTES {
            assert_eq!(quote(&format!("a{q}b")), format!("'a{q}{q}b'"));
        }
        assert_eq!(quote("‘’‚‛'"), "'‘‘’’‚‚‛‛'''");
    }

    #[test]
    fn quoted_values_parse_intact() {
        let mut text = String::from(BOM);
        for v in HOSTILE.iter().chain(&["ёлка", "plain"]) {
            text.push_str(&format!("Write-Output {}\r\n", quote(v)));
        }
        let Some(p) = parse(&text) else { return };
        assert_eq!(p.errors, Vec::<String>::new());
        let mut expected: Vec<&str> = HOSTILE.to_vec();
        expected.extend(["ёлка", "plain"]);
        assert_eq!(p.strings, expected);
        assert!(p.commands.iter().all(|c| c == "Write-Output"), "{p:?}");
    }

    #[test]
    fn comment_text_stays_on_one_line_and_in_its_block() {
        assert_eq!(comment("a\r\nb\rc\nd"), "a  b c d");
        assert_eq!(comment("x #> y <# z"), "x  y  z");
        assert_eq!(comment("<<##>>"), "<>");
        let lines: Vec<String> = comment_lines("a\r\nb\rc\nd", "# ").collect();
        assert_eq!(lines, ["# a", "# b", "# c", "# d"]);
    }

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
