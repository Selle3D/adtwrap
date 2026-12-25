//! `.reg` files to PSADT: an exported registry file becomes `Set-ADTRegistryKey` and
//! `Remove-ADTRegistryKey` calls. Keys under HKEY_CURRENT_USER go where the package can
//! reach them ([`UserKeys`]): plain HKCU calls in a package that runs as the user; for one
//! running as SYSTEM, the per-user part (Active Setup) or every profile through
//! `Invoke-ADTAllUsersRegistryAction`.

use adtwrap_types::{ParamValue, PerUserValue, RegistryType};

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

/// Decodes a `.reg` file as Regedit writes it: UTF-16 with a BOM, or ANSI for REGEDIT4,
/// which `ansi` reads. One saved as UTF-8 by an editor is read as that.
pub fn decode(bytes: &[u8], ansi: impl Fn(&[u8]) -> String) -> String {
    if bytes.starts_with(&[0xFF, 0xFE]) {
        let units: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
        std::str::from_utf8(bytes).map_or_else(|_| ansi(bytes), str::to_string)
    }
}

/// What becomes of the keys under HKEY_CURRENT_USER.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UserKeys {
    /// Every profile on the machine through `Invoke-ADTAllUsersRegistryAction`, for a
    /// package running as SYSTEM.
    AllUsers,
    /// Plain HKCU calls, for a package that runs as the signed-in user.
    CurrentUser,
    /// Values for the package's per-user part, which Active Setup writes as each user.
    PerUser,
}

/// A `.reg` file's contents as PowerShell, and with [`UserKeys::PerUser`] its HKCU part as
/// per-user values.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Converted {
    pub script: String,
    pub per_user: Vec<PerUserValue>,
}

pub fn convert(text: &str, user_keys: UserKeys) -> Result<Converted, RegError> {
    let ops = parse(text)?;
    let (user, machine): (Vec<&Op>, Vec<&Op>) = ops.iter().partition(|op| is_user(key_of(op)));
    let mut out = Vec::new();
    for op in machine {
        out.push(render(op, false));
    }
    let mut per_user = Vec::new();
    match user_keys {
        _ if user.is_empty() => {}
        UserKeys::AllUsers => {
            out.push("Invoke-ADTAllUsersRegistryAction -ScriptBlock {".to_string());
            for op in user {
                out.push(format!("    {}", render(op, true)));
            }
            out.push("}".to_string());
        }
        UserKeys::CurrentUser => out.extend(user.into_iter().map(|op| render(op, false))),
        UserKeys::PerUser => per_user = user.into_iter().map(per_user_value).collect(),
    }
    Ok(Converted {
        script: out.join("\n"),
        per_user,
    })
}

/// An HKCU operation as a per-user value; the key loses its hive.
fn per_user_value(op: &Op) -> PerUserValue {
    let key = |k: &str| {
        let short = short(k);
        short
            .strip_prefix("HKCU")
            .unwrap_or(&short)
            .trim_start_matches('\\')
            .to_string()
    };
    match op {
        Op::DeleteKey { key: k } => PerUserValue {
            key: key(k),
            delete: true,
            ..Default::default()
        },
        Op::CreateKey { key: k } => PerUserValue {
            key: key(k),
            kind: RegistryType::Key,
            ..Default::default()
        },
        Op::DeleteValue { key: k, name } => PerUserValue {
            key: key(k),
            // An empty name with delete would remove the whole key.
            name: value_name(name).to_string(),
            delete: true,
            ..Default::default()
        },
        Op::Set {
            key: k,
            name,
            value,
        } => {
            let (kind, value) = match value {
                Value::String(s) => (RegistryType::String, ParamValue::String(s.clone())),
                Value::ExpandString(s) => {
                    (RegistryType::ExpandString, ParamValue::String(s.clone()))
                }
                Value::MultiString(list) => (
                    RegistryType::MultiString,
                    ParamValue::Array(list.iter().map(|s| s.as_str().into()).collect()),
                ),
                Value::DWord(n) => (RegistryType::DWord, ParamValue::Int(i64::from(*n))),
                // A QWord above i64 keeps its bits.
                Value::QWord(n) => (RegistryType::QWord, ParamValue::Int(*n as i64)),
                Value::Binary(b) => (
                    RegistryType::Binary,
                    ParamValue::String(
                        b.iter()
                            .map(|x| format!("{x:02x}"))
                            .collect::<Vec<_>>()
                            .join(","),
                    ),
                ),
            };
            PerUserValue {
                key: key(k),
                name: name.clone(),
                kind,
                value: Some(value),
                delete: false,
            }
        }
    }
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
        if let Some((hive, rest)) = key.split_at_checked(long.len())
            && hive.eq_ignore_ascii_case(long)
        {
            return format!("{s}{rest}");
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
    // The older format keeps text values as ANSI bytes, the newer as UTF-16.
    let mut ansi = false;
    let mut key: Option<String> = None;
    for (n, line) in lines {
        if line.is_empty() || line.starts_with(';') {
            continue;
        }
        if line.starts_with("Windows Registry Editor") || line == "REGEDIT4" {
            ansi = line == "REGEDIT4";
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
        let value = parse_value(data, ansi).map_err(|m| err(n, &m))?;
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

fn parse_value(data: &str, ansi: bool) -> Result<Value, String> {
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
    let text = |bytes: &[u8]| {
        if ansi {
            // Latin-1, which Western code pages share.
            bytes.iter().map(|b| char::from(*b)).collect()
        } else {
            utf16(bytes)
        }
    };
    match kind {
        "hex" => Ok(Value::Binary(bytes)),
        "hex(2)" => Ok(Value::ExpandString(
            text(&bytes).trim_end_matches('\0').to_string(),
        )),
        "hex(7)" => Ok(Value::MultiString(
            text(&bytes)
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

    /// The older format's text values are single bytes, and a key with other letters than
    /// English ones where a hive's name would end is just a key.
    #[test]
    fn older_files_and_other_letters() {
        let old = "REGEDIT4\n\n[HKEY_LOCAL_MACHINE\\SOFTWARE\\Malmö]\n\"P\"=hex(2):25,54,45,4d,50,25,5c,e5,00\n\"L\"=hex(7):61,00,62,00,00\n";
        let c = convert(old, UserKeys::AllUsers).unwrap();
        assert!(c.script.contains("%TEMP%\\å"), "{}", c.script);
        assert!(
            c.script.contains("'a', 'b'") || c.script.contains("'a','b'"),
            "{}",
            c.script
        );
        assert!(c.script.contains("HKLM\\SOFTWARE\\Malmö"), "{}", c.script);
        let key = "HKEY_LOCAL_MACHINÅ\\x";
        assert_eq!(short(key), key);
    }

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
        let ps = convert(SAMPLE, UserKeys::AllUsers).unwrap().script;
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
    fn user_keys_go_where_the_package_reaches_them() {
        let user = convert(SAMPLE, UserKeys::CurrentUser).unwrap();
        assert!(!user.script.contains("Invoke-ADTAllUsersRegistryAction"));
        assert!(!user.script.contains("-SID"));
        assert!(user.script.lines().any(|l| l
            == r"Set-ADTRegistryKey -LiteralPath 'HKCU\Software\Contoso\App' -Name 'Theme' -Type String -Value 'dark'"));
        assert!(user.per_user.is_empty());

        let machine = convert(SAMPLE, UserKeys::PerUser).unwrap();
        assert!(!machine.script.contains("HKCU"));
        assert!(machine.script.contains(r"'HKLM\SOFTWARE\Contoso\App'"));
        assert_eq!(
            machine.per_user,
            vec![PerUserValue {
                key: r"Software\Contoso\App".into(),
                name: "Theme".into(),
                kind: RegistryType::String,
                value: Some("dark".into()),
                delete: false,
            }]
        );

        let more = convert(
            "REGEDIT4\n\n[-HKEY_CURRENT_USER\\Software\\Old]\n\n[HKEY_CURRENT_USER\\Software\\New]\n\"Old\"=-\n\"Count\"=dword:ffffffff\n\"Blob\"=hex:de,ad\n",
            UserKeys::PerUser,
        )
        .unwrap();
        let v = &more.per_user;
        assert!(v[0].delete && v[0].name.is_empty() && v[0].key == r"Software\Old");
        assert!(v[1].delete && v[1].name == "Old");
        assert_eq!(v[2].value, Some(ParamValue::Int(0xffff_ffff)));
        assert_eq!(v[3].value, Some("de,ad".into()));
        assert_eq!(v[3].kind, RegistryType::Binary);
    }

    #[test]
    fn default_values_are_named_default() {
        let ps = convert(
            "Windows Registry Editor Version 5.00\n\n[HKEY_LOCAL_MACHINE\\SOFTWARE\\Contoso]\n@=-\n",
            UserKeys::AllUsers,
        )
        .unwrap()
        .script;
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
        let ansi = |b: &[u8]| b.iter().map(|b| char::from(*b)).collect::<String>();
        assert_eq!(decode(&bytes, ansi), "REGEDIT4");
        assert_eq!(decode("Malmö".as_bytes(), ansi), "Malmö");
        assert_eq!(decode(b"Malm\xF6", ansi), "Malmö");
    }

    #[test]
    fn errors_name_the_line() {
        let e = convert(
            "Windows Registry Editor Version 5.00\n\n\"x\"=\"y\"\n",
            UserKeys::AllUsers,
        )
        .unwrap_err();
        assert_eq!(e.line, 3);
    }

    #[test]
    fn output_parses() {
        if !cfg!(windows) {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("reg.ps1");
        std::fs::write(&f, convert(SAMPLE, UserKeys::AllUsers).unwrap().script).unwrap();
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
