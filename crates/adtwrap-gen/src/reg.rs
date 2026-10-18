//! `.reg` files to PSADT: an exported registry file becomes `Set-ADTRegistryKey` and
//! `Remove-ADTRegistryKey` calls. Keys under HKEY_CURRENT_USER are applied to every user
//! profile through `Invoke-ADTAllUsersRegistryAction`, which is what a deployment running as
//! SYSTEM needs.

use crate::ps::quote;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("line {line}: {message}")]
pub struct RegError {
    pub line: usize,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq)]
enum Value {
    String(String),
    ExpandString(String),
    MultiString(Vec<String>),
    DWord(u32),
    QWord(u64),
    Binary(Vec<u8>),
}

#[derive(Debug, Clone, PartialEq)]
enum Op {
    DeleteKey {
        key: String,
    },
    CreateKey {
        key: String,
    },
    Set {
        key: String,
        name: String,
        value: Value,
    },
    DeleteValue {
        key: String,
        name: String,
    },
}

/// Decodes a `.reg` file as Regedit writes it: UTF-16 with a BOM, or ANSI for REGEDIT4.
pub fn decode(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xFF, 0xFE]) {
        let units: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes)).into_owned()
    }
}

/// The PowerShell for a `.reg` file's contents.
pub fn to_powershell(text: &str) -> Result<String, RegError> {
    let ops = parse(text)?;
    let (user, machine): (Vec<&Op>, Vec<&Op>) = ops.iter().partition(|op| is_user(key_of(op)));
    let mut out = Vec::new();
    for op in machine {
        out.push(render(op, false));
    }
    if !user.is_empty() {
        out.push("Invoke-ADTAllUsersRegistryAction -ScriptBlock {".to_string());
        for op in user {
            out.push(format!("    {}", render(op, true)));
        }
        out.push("}".to_string());
    }
    Ok(out.join("\n"))
}

fn key_of(op: &Op) -> &str {
    match op {
        Op::DeleteKey { key } | Op::CreateKey { key } => key,
        Op::Set { key, .. } | Op::DeleteValue { key, .. } => key,
    }
}

fn is_user(key: &str) -> bool {
    let k = key.to_ascii_uppercase();
    k.starts_with("HKEY_CURRENT_USER\\") || k == "HKEY_CURRENT_USER" || k.starts_with("HKCU\\")
}

/// `HKEY_LOCAL_MACHINE\x` → `HKLM\x`, the form PSADT documents.
fn short(key: &str) -> String {
    for (long, s) in [
        ("HKEY_LOCAL_MACHINE", "HKLM"),
        ("HKEY_CURRENT_USER", "HKCU"),
        ("HKEY_CLASSES_ROOT", "HKCR"),
        ("HKEY_USERS", "HKU"),
        ("HKEY_CURRENT_CONFIG", "HKCC"),
    ] {
        if key.len() >= long.len() && key[..long.len()].eq_ignore_ascii_case(long) {
            return format!("{s}{}", &key[long.len()..]);
        }
    }
    key.to_string()
}

fn render(op: &Op, user: bool) -> String {
    let sid = if user { " -SID $_.SID" } else { "" };
    match op {
        Op::DeleteKey { key } => {
            format!(
                "Remove-ADTRegistryKey -LiteralPath {} -Recurse{sid}",
                quote(&short(key))
            )
        }
        Op::CreateKey { key } => format!(
            "Set-ADTRegistryKey -LiteralPath {}{sid}",
            quote(&short(key))
        ),
        Op::DeleteValue { key, name } => format!(
            "Remove-ADTRegistryKey -LiteralPath {} -Name {}{sid}",
            quote(&short(key)),
            quote(value_name(name))
        ),
        Op::Set { key, name, value } => {
            let (ty, v) = match value {
                Value::String(s) => ("String", quote(s)),
                Value::ExpandString(s) => ("ExpandString", quote(s)),
                Value::MultiString(list) => (
                    "MultiString",
                    format!(
                        "@({})",
                        list.iter().map(|s| quote(s)).collect::<Vec<_>>().join(", ")
                    ),
                ),
                Value::DWord(n) => ("DWord", n.to_string()),
                Value::QWord(n) => ("QWord", n.to_string()),
                Value::Binary(b) => (
                    "Binary",
                    if b.is_empty() {
                        "([byte[]]@())".into()
                    } else {
                        format!(
                            "([byte[]]@({}))",
                            b.iter()
                                .map(|x| format!("0x{x:02X}"))
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                    },
                ),
            };
            format!(
                "Set-ADTRegistryKey -LiteralPath {} -Name {} -Type {ty} -Value {v}{sid}",
                quote(&short(key)),
                quote(value_name(name))
            )
        }
    }
}

/// The default value (`@` in a .reg file) is `(Default)` to PSADT, which rejects an empty name.
fn value_name(name: &str) -> &str {
    if name.is_empty() { "(Default)" } else { name }
}

fn parse(text: &str) -> Result<Vec<Op>, RegError> {
    // Join continuation lines (`\` at the end) first, keeping the first line's number.
    let mut lines: Vec<(usize, String)> = Vec::new();
    let mut pending: Option<(usize, String)> = None;
    for (i, raw) in text.lines().enumerate() {
        let raw = raw.trim_end_matches('\r');
        match pending.take() {
            Some((n, mut acc)) => {
                acc.push_str(raw.trim_start());
                if acc.ends_with('\\') && !acc.ends_with("\\\\\"") {
                    acc.pop();
                    pending = Some((n, acc));
                } else {
                    lines.push((n, acc));
                }
            }
            None => {
                let t = raw.trim();
                if t.ends_with('\\') && t.contains('=') && !t.starts_with('[') && !t.ends_with("\"")
                {
                    pending = Some((i + 1, t[..t.len() - 1].to_string()));
                } else {
                    lines.push((i + 1, t.to_string()));
                }
            }
        }
    }
    if let Some(p) = pending {
        lines.push(p);
    }

    let err = |line: usize, message: &str| RegError {
        line,
        message: message.into(),
    };
    let mut ops = Vec::new();
    let mut key: Option<String> = None;
    for (n, line) in lines {
        if line.is_empty() || line.starts_with(';') {
            continue;
        }
        if line.starts_with("Windows Registry Editor") || line == "REGEDIT4" {
            continue;
        }
        if let Some(inner) = line.strip_prefix('[') {
            let inner = inner
                .strip_suffix(']')
                .ok_or_else(|| err(n, "a key line must end with ]"))?;
            if let Some(k) = inner.strip_prefix('-') {
                ops.push(Op::DeleteKey { key: k.to_string() });
                key = None;
            } else {
                ops.push(Op::CreateKey {
                    key: inner.to_string(),
                });
                key = Some(inner.to_string());
            }
            continue;
        }
        let k = key
            .clone()
            .ok_or_else(|| err(n, "a value before any [key]"))?;
        let (name, rest) = if let Some(r) = line.strip_prefix('@') {
            (String::new(), r.trim_start())
        } else if line.starts_with('"') {
            let (name, used) =
                read_string(&line).ok_or_else(|| err(n, "unterminated value name"))?;
            (name, line[used..].trim_start())
        } else {
            return Err(err(n, "expected \"name\"=value or @=value"));
        };
        let data = rest
            .strip_prefix('=')
            .ok_or_else(|| err(n, "expected ="))?
            .trim();
        if data == "-" {
            // A key line that was only there to hold this deletion creates nothing.
            if matches!(ops.last(), Some(Op::CreateKey { key: last }) if *last == k) {
                ops.pop();
            }
            ops.push(Op::DeleteValue { key: k, name });
            continue;
        }
        let value = parse_value(data).map_err(|m| err(n, &m))?;
        if matches!(ops.last(), Some(Op::CreateKey { key: last }) if *last == k) {
            ops.pop();
        }
        ops.push(Op::Set {
            key: k,
            name,
            value,
        });
    }
    Ok(ops)
}

/// A `"..."` string with `\\` and `\"` escapes; returns it and the bytes used.
fn read_string(s: &str) -> Option<(String, usize)> {
    let mut out = String::new();
    let mut chars = s.char_indices().skip(1);
    while let Some((i, c)) = chars.next() {
        match c {
            '\\' => {
                let (_, next) = chars.next()?;
                out.push(next);
            }
            '"' => return Some((out, i + 1)),
            c => out.push(c),
        }
    }
    None
}

fn hex_bytes(s: &str) -> Result<Vec<u8>, String> {
    s.split(',')
        .map(str::trim)
        .filter(|b| !b.is_empty())
        .map(|b| u8::from_str_radix(b, 16).map_err(|_| format!("`{b}` is not a hex byte")))
        .collect()
}

fn utf16(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    String::from_utf16_lossy(&units)
}

fn parse_value(data: &str) -> Result<Value, String> {
    if data.starts_with('"') {
        let (s, _) = read_string(data).ok_or("unterminated string")?;
        return Ok(Value::String(s));
    }
    if let Some(h) = data.strip_prefix("dword:") {
        return u32::from_str_radix(h.trim(), 16)
            .map(Value::DWord)
            .map_err(|_| format!("`{h}` is not a dword"));
    }
    let (kind, hex) = data.split_once(':').ok_or("unknown value type")?;
    let bytes = hex_bytes(hex)?;
    match kind {
        "hex" => Ok(Value::Binary(bytes)),
        "hex(2)" => Ok(Value::ExpandString(
            utf16(&bytes).trim_end_matches('\0').to_string(),
        )),
        "hex(7)" => Ok(Value::MultiString(
            utf16(&bytes)
                .trim_end_matches('\0')
                .split('\0')
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect(),
        )),
        "hex(b)" => {
            let mut b = [0u8; 8];
            for (i, x) in bytes.iter().take(8).enumerate() {
                b[i] = *x;
            }
            Ok(Value::QWord(u64::from_le_bytes(b)))
        }
        "hex(4)" => {
            let mut b = [0u8; 4];
            for (i, x) in bytes.iter().take(4).enumerate() {
                b[i] = *x;
            }
            Ok(Value::DWord(u32::from_le_bytes(b)))
        }
        "hex(0)" => Ok(Value::Binary(bytes)),
        other => Err(format!("value type `{other}` is not supported")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"Windows Registry Editor Version 5.00

[HKEY_LOCAL_MACHINE\SOFTWARE\Contoso\App]
"Server"="app.contoso.local"
"Port"=dword:00001f90
@="default"
"Path"=hex(2):25,00,50,00,72,00,6f,00,67,00,72,00,61,00,6d,00,46,00,69,00,6c,00,\
  65,00,73,00,25,00,00,00
"List"=hex(7):61,00,00,00,62,00,00,00,00,00
"Big"=hex(b):01,00,00,00,00,00,00,00
"Blob"=hex:de,ad,be,ef
"Old"=-
"Quote"="say \"hi\" \\ bye"

[-HKEY_LOCAL_MACHINE\SOFTWARE\Contoso\Legacy]

[HKEY_CURRENT_USER\Software\Contoso\App]
"Theme"="dark"
"#;

    #[test]
    fn converts_a_regedit_export() {
        let ps = to_powershell(SAMPLE).unwrap();
        let lines: Vec<&str> = ps.lines().collect();
        assert_eq!(
            lines[0],
            r"Set-ADTRegistryKey -LiteralPath 'HKLM\SOFTWARE\Contoso\App' -Name 'Server' -Type String -Value 'app.contoso.local'"
        );
        assert!(ps.contains("-Name 'Port' -Type DWord -Value 8080"));
        assert!(ps.contains("-Name '(Default)' -Type String -Value 'default'"));
        assert!(!ps.contains("-Name ''"));
        assert!(ps.contains("-Name 'Path' -Type ExpandString -Value '%ProgramFiles%'"));
        assert!(ps.contains("-Name 'List' -Type MultiString -Value @('a', 'b')"));
        assert!(ps.contains("-Name 'Big' -Type QWord -Value 1"));
        assert!(ps.contains("-Type Binary -Value ([byte[]]@(0xDE, 0xAD, 0xBE, 0xEF))"));
        assert!(ps.contains(
            r"Remove-ADTRegistryKey -LiteralPath 'HKLM\SOFTWARE\Contoso\App' -Name 'Old'"
        ));
        assert!(ps.contains(r#"-Value 'say "hi" \ bye'"#));
        assert!(ps.contains(
            r"Remove-ADTRegistryKey -LiteralPath 'HKLM\SOFTWARE\Contoso\Legacy' -Recurse"
        ));
        assert!(ps.contains("Invoke-ADTAllUsersRegistryAction -ScriptBlock {"));
        assert!(ps.contains(r"    Set-ADTRegistryKey -LiteralPath 'HKCU\Software\Contoso\App' -Name 'Theme' -Type String -Value 'dark' -SID $_.SID"));
    }

    #[test]
    fn default_values_are_named_default() {
        let ps = to_powershell(
            "Windows Registry Editor Version 5.00\n\n[HKEY_LOCAL_MACHINE\\SOFTWARE\\Contoso]\n@=-\n",
        )
        .unwrap();
        assert_eq!(
            ps.trim_end(),
            r"Remove-ADTRegistryKey -LiteralPath 'HKLM\SOFTWARE\Contoso' -Name '(Default)'"
        );
    }

    #[test]
    fn utf16_files_are_decoded() {
        let bytes: Vec<u8> = [0xFF, 0xFE]
            .into_iter()
            .chain("REGEDIT4".encode_utf16().flat_map(u16::to_le_bytes))
            .collect();
        assert_eq!(decode(&bytes), "REGEDIT4");
    }

    #[test]
    fn errors_name_the_line() {
        let e = to_powershell("Windows Registry Editor Version 5.00\n\n\"x\"=\"y\"\n").unwrap_err();
        assert_eq!(e.line, 3);
    }

    #[test]
    fn output_parses() {
        if !cfg!(windows) {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("reg.ps1");
        std::fs::write(&f, to_powershell(SAMPLE).unwrap()).unwrap();
        let check = format!(
            "$e=$null; [void][System.Management.Automation.Language.Parser]::ParseFile('{}', [ref]$null, [ref]$e); $e.Count",
            f.display()
        );
        let out = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", &check])
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "0");
    }
}
