//! Reads the differences `snapshot.ps1` writes in the sandbox, takes out what Windows
//! changes on its own and what the ignore lists name, and folds what is left into a
//! [`Footprint`]: per category, a new folder or key standing for what is new beneath it.

use std::collections::{BTreeMap, HashSet};

use adtwrap_types::footprint::{
    Category, Change, DetectionSuggestion, Footprint, FootprintLine, UninstallEntry, Verdict,
};
use adtwrap_types::{DetectionRule, FileCheck, RegistryCheck, VersionOp};

/// What Windows itself changes in a fresh sandbox while a package installs and uninstalls:
/// measured with packages that leave nothing of their own.
pub const BUILTIN_IGNORE: &str = include_str!("footprint-ignore.txt");

/// At most this many lines are kept in a footprint; the rest is counted in `more`.
pub const MAX_LINES: usize = 300;

/// Whether a line is one a security review asks about, kept whatever the cap.
fn reviewed(c: Category) -> bool {
    matches!(c, Category::Services | Category::Tasks | Category::Firewall)
}

/// `lines` cut to [`MAX_LINES`], in their order, and how many were left out. Services,
/// scheduled tasks and firewall rules are all kept; files and keys give way to them.
fn cap(lines: Vec<FootprintLine>) -> (Vec<FootprintLine>, usize) {
    let keep_others =
        MAX_LINES.saturating_sub(lines.iter().filter(|l| reviewed(l.category)).count());
    let mut others = 0;
    let mut more = 0;
    let kept = lines
        .into_iter()
        .filter(|l| {
            if reviewed(l.category) {
                return true;
            }
            others += 1;
            let keep = others <= keep_others;
            if !keep {
                more += 1;
            }
            keep
        })
        .collect();
    (kept, more)
}

/// One record of a difference file: `+|-|~ <tab> kind <tab> identity <tab> payload`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub change: Change,
    /// `F` file, `D` folder, `R` registry, `S` service, `T` task, `W` firewall, `E` variable.
    pub kind: char,
    /// As shown: a path, `key`, `key|value`, a name.
    pub item: String,
    pub detail: String,
}

impl Entry {
    pub fn category(&self) -> Category {
        let lower = self.item.to_ascii_lowercase();
        match self.kind {
            'F' if lower.ends_with(".lnk") || lower.ends_with(".url") => Category::Shortcuts,
            'F' | 'D' => Category::Files,
            'R' if lower.contains(r"\microsoft\windows\currentversion\uninstall\") => {
                Category::UninstallEntries
            }
            'R' => Category::Registry,
            'S' => Category::Services,
            'T' => Category::Tasks,
            'W' => Category::Firewall,
            _ => Category::Environment,
        }
    }

    /// The name an ignore pattern's prefix uses for this entry's kind.
    fn kind_name(&self) -> &'static str {
        match self.kind {
            'F' | 'D' => "file",
            'R' => "registry",
            'S' => "service",
            'T' => "task",
            'W' => "firewall",
            _ => "env",
        }
    }

    /// A folder, or a registry key without a value name: what other entries fold into.
    fn is_container(&self) -> bool {
        self.kind == 'D' || (self.kind == 'R' && !self.item.contains('|'))
    }
}

/// Parses a difference file. Lines that do not have the shape are skipped.
pub fn parse(text: &str) -> Vec<Entry> {
    text.lines()
        .filter_map(|line| {
            let mut parts = line.splitn(4, '\t');
            let change = match parts.next()? {
                "+" => Change::Added,
                "-" => Change::Removed,
                "~" => Change::Changed,
                _ => return None,
            };
            let kind = parts.next()?.chars().next()?;
            let identity = parts.next()?;
            let detail = parts.next().unwrap_or("").trim_end_matches('\r');
            let item = if kind == 'R' {
                registry_item(identity)
            } else {
                identity.to_string()
            };
            Some(Entry {
                change,
                kind,
                item,
                detail: detail.to_string(),
            })
        })
        .collect()
}

/// `key|"name"` (as `reg export` quotes it) to `key|name`; `key|@` to `key|(Default)`;
/// `key|` (the key itself) to `key`.
fn registry_item(identity: &str) -> String {
    let (key, name) = identity.split_once('|').unwrap_or((identity, ""));
    if name.is_empty() {
        return key.to_string();
    }
    let name = if name == "@" {
        "(Default)".to_string()
    } else {
        let inner = name
            .strip_prefix('"')
            .and_then(|n| n.strip_suffix('"'))
            .unwrap_or(name);
        inner.replace("\\\"", "\"").replace("\\\\", "\\")
    };
    format!("{key}|{name}")
}

/// Ignore patterns, one per line; `#` starts a comment. A pattern may start with `file:`,
/// `registry:`, `service:`, `task:`, `firewall:` or `env:` to apply to that kind only.
/// `*` stands for any run of characters, case does not matter, and a pattern ending in
/// `\*` also covers the folder or key itself and the key's values.
#[derive(Debug, Clone, Default)]
pub struct Ignore {
    patterns: Vec<(Option<String>, String)>,
}

const KINDS: [&str; 6] = ["file", "registry", "service", "task", "firewall", "env"];

impl Ignore {
    pub fn builtin() -> Self {
        let mut i = Self::default();
        i.add(BUILTIN_IGNORE);
        i
    }

    pub fn add(&mut self, text: &str) {
        for line in text.lines() {
            self.add_pattern(line);
        }
    }

    pub fn add_pattern(&mut self, line: &str) {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            return;
        }
        let (kind, pattern) = match line.split_once(':') {
            Some((k, p)) if KINDS.contains(&k.to_ascii_lowercase().as_str()) => {
                (Some(k.to_ascii_lowercase()), p.trim())
            }
            _ => (None, line),
        };
        self.patterns.push((kind, pattern.to_ascii_lowercase()));
    }

    pub fn matches(&self, entry: &Entry) -> bool {
        let item = entry.item.to_ascii_lowercase();
        self.patterns.iter().any(|(kind, p)| {
            if kind.as_deref().is_some_and(|k| k != entry.kind_name()) {
                return false;
            }
            if glob(p, &item) {
                return true;
            }
            match p.strip_suffix(r"\*") {
                Some(base) => {
                    glob(base, &item)
                        || item
                            .split_once('|')
                            .is_some_and(|(key, _)| glob(base, key) || glob(p, key))
                }
                None => false,
            }
        })
    }
}

/// `*` matches any run of characters (backslashes included); everything else literally.
/// Both sides are expected in lower case.
fn glob(pattern: &str, text: &str) -> bool {
    let p = pattern.as_bytes();
    let t = text.as_bytes();
    let (mut pi, mut ti) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while ti < t.len() {
        if pi < p.len() && p[pi] == b'*' {
            star = Some((pi, ti));
            pi += 1;
        } else if pi < p.len() && p[pi] == t[ti] {
            pi += 1;
            ti += 1;
        } else if let Some((sp, st)) = star {
            pi = sp + 1;
            ti = st + 1;
            star = Some((sp, st + 1));
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|&c| c == b'*')
}

/// The parents of a path or key, nearest last: `a\b\c` gives `a`, `a\b`; a registry value
/// `k|v` gives `k`'s parents and `k`.
fn ancestors(item: &str) -> Vec<&str> {
    let (base, is_value) = match item.split_once('|') {
        Some((key, _)) => (key, true),
        None => (item, false),
    };
    let mut out: Vec<&str> = base
        .match_indices('\\')
        .map(|(i, _)| &base[..i])
        .filter(|s| !s.is_empty())
        .collect();
    if is_value {
        out.push(base);
    }
    out
}

/// The key of a registry entry: `k|v` gives `k`, a key itself.
fn registry_key(item: &str) -> &str {
    item.split_once('|').map_or(item, |(k, _)| k)
}

/// COM classes added or removed whole that hold nothing but an `AppID` value: Windows
/// registers these for its own services as they start and drops them as they stop, under
/// GUIDs that differ from one sandbox to the next. A class an installer registers has a
/// server (`InprocServer32`, `LocalServer32`) as well.
fn windows_com_classes(entries: &[Entry]) -> HashSet<String> {
    let mut values: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    let mut changes: BTreeMap<String, Change> = BTreeMap::new();
    for e in entries.iter().filter(|e| e.kind == 'R') {
        let lower = e.item.to_ascii_lowercase();
        let key = registry_key(&lower);
        let Some(class) = key
            .find(r"\clsid\{")
            .and_then(|i| key[i + 7..].find('}').map(|j| &key[..i + 8 + j]))
        else {
            continue;
        };
        let rest = &lower[class.len()..];
        let list = values.entry(class.to_string()).or_default();
        let whole = *changes.entry(class.to_string()).or_insert(e.change);
        if e.change == Change::Changed || e.change != whole {
            list.push("changed");
        } else if !rest.is_empty() {
            list.push(if rest == "|appid" { "appid" } else { "other" });
        }
    }
    values
        .into_iter()
        .filter(|(_, v)| v == &["appid"])
        .map(|(k, _)| k)
        .collect()
}

/// Builds the footprint of a difference: drops ignored entries, counts the rest per
/// category and folds entries into the outermost new folder or key above them. With
/// `judge`, an empty result is [`Verdict::Clean`] and anything else
/// [`Verdict::LeftBehind`].
pub fn build(entries: &[Entry], ignore: &Ignore, judge: bool) -> Footprint {
    let com = windows_com_classes(entries);
    let (kept, ignored): (Vec<&Entry>, Vec<&Entry>) = entries.iter().partition(|e| {
        !ignore.matches(e) && !com.contains(registry_key(&e.item).to_ascii_lowercase().as_str())
    });
    let mut counts: BTreeMap<Category, u32> = BTreeMap::new();
    for e in &kept {
        *counts.entry(e.category()).or_default() += 1;
    }
    let containers: HashSet<(Change, Category, String)> = kept
        .iter()
        .filter(|e| e.is_container())
        .map(|e| (e.change, e.category(), e.item.to_ascii_lowercase()))
        .collect();
    let mut lines: BTreeMap<(Category, Change, String), FootprintLine> = BTreeMap::new();
    let mut folded: Vec<(Category, Change, String)> = Vec::new();
    for e in &kept {
        let lower = e.item.to_ascii_lowercase();
        let parent = ancestors(&lower)
            .into_iter()
            .find(|a| containers.contains(&(e.change, e.category(), a.to_string())));
        match parent {
            Some(p) => folded.push((e.category(), e.change, p.to_string())),
            None => {
                lines.insert(
                    (e.category(), e.change, lower),
                    FootprintLine {
                        change: e.change,
                        category: e.category(),
                        item: e.item.clone(),
                        detail: e.detail.clone(),
                        children: 0,
                    },
                );
            }
        }
    }
    for key in folded {
        if let Some(line) = lines.get_mut(&key) {
            line.children += 1;
        }
    }
    let lines: Vec<FootprintLine> = lines.into_values().collect();
    let (lines, more) = cap(lines);
    let verdict = match (judge, kept.is_empty()) {
        (false, _) => Verdict::Changes,
        (true, true) => Verdict::Clean,
        (true, false) => Verdict::LeftBehind,
    };
    Footprint {
        verdict,
        total: u32::try_from(kept.len()).unwrap_or(u32::MAX),
        counts: counts.into_iter().collect(),
        lines,
        more: u32::try_from(more).unwrap_or(u32::MAX),
        ignored: u32::try_from(ignored.len()).unwrap_or(u32::MAX),
        shared: Vec::new(),
        file: String::new(),
    }
}

/// Which of `frameworks` (MSIX package folders the sandbox says hold a framework) the
/// difference added under WindowsApps, each with the ignore pattern for its folder.
pub fn added_frameworks(entries: &[Entry], frameworks: &[String]) -> Vec<(String, String)> {
    const ROOT: &str = r"C:\Program Files\WindowsApps\";
    let mut out: Vec<(String, String)> = Vec::new();
    for name in frameworks {
        // The sandbox wrote the names: only a package's folder goes into a pattern.
        let plain = name.split('_').count() == 5
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '~'));
        let folder = format!("{ROOT}{name}");
        if plain
            && !out.iter().any(|(n, _)| n.eq_ignore_ascii_case(name))
            && entries.iter().any(|e| {
                e.kind == 'D' && e.change == Change::Added && e.item.eq_ignore_ascii_case(&folder)
            })
        {
            out.push((name.clone(), format!(r"file:{folder}\*")));
        }
    }
    out
}

/// The entries an install's difference added to Add/Remove Programs, machine-wide or per
/// user, leaving out those hidden as system components and those without a version.
pub fn uninstall_entries(entries: &[Entry]) -> Vec<UninstallEntry> {
    const UNINSTALL: &str = r"\microsoft\windows\currentversion\uninstall\";
    // Uninstall entries: key -> (value name -> data), from what was added.
    let mut keys: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    for e in entries
        .iter()
        .filter(|e| e.kind == 'R' && e.change == Change::Added)
    {
        let Some((key, value)) = e.item.split_once('|') else {
            continue;
        };
        let lower = key.to_ascii_lowercase();
        let Some(at) = lower.find(UNINSTALL) else {
            continue;
        };
        if key[at + UNINSTALL.len()..].contains('\\') {
            continue;
        }
        keys.entry(key.to_string())
            .or_default()
            .insert(value.to_ascii_lowercase(), unquote(&e.detail));
    }
    keys.into_iter()
        .filter_map(|(key, values)| {
            let version = values.get("displayversion").filter(|v| !v.is_empty())?;
            if values
                .get("systemcomponent")
                .is_some_and(|v| v.ends_with('1'))
            {
                return None;
            }
            let id = key.rsplit('\\').next().unwrap_or_default();
            let msi = values
                .get("windowsinstaller")
                .is_some_and(|v| v.ends_with('1'))
                && id.starts_with('{');
            let text = |name: &str| values.get(name).filter(|v| !v.is_empty()).cloned();
            Some(UninstallEntry {
                display_name: text("displayname").unwrap_or_default(),
                display_version: version.clone(),
                uninstall_string: text("uninstallstring"),
                quiet_uninstall_string: text("quietuninstallstring"),
                msi,
                key,
            })
        })
        .collect()
}

/// Detection rules an install's difference suggests: each new uninstall entry (as an MSI
/// rule when Windows Installer wrote it, else its DisplayVersion), then the largest program
/// the install added under Program Files, by file version.
pub fn suggest_detection(entries: &[Entry]) -> Vec<DetectionSuggestion> {
    let mut out: Vec<DetectionSuggestion> = uninstall_entries(entries)
        .iter()
        .map(|u| DetectionSuggestion {
            title: format!("Uninstall entry {} {}", u.display_name, u.display_version)
                .replace("  ", " "),
            rule: uninstall_rule(u),
        })
        .collect();

    // The main program: the largest .exe added under Program Files that is not an
    // uninstaller or updater.
    let skip = [
        "unins", "uninst", "setup", "update", "crash", "report", "helper",
    ];
    let program = entries
        .iter()
        .filter(|e| e.kind == 'F' && e.change == Change::Added)
        .filter_map(|e| {
            let lower = e.item.to_ascii_lowercase();
            let (folder, file) = e.item.rsplit_once('\\')?;
            let (var, rest) = if let Some(r) = strip_prefix_ci(folder, r"C:\Program Files (x86)") {
                ("%ProgramFiles(x86)%", r)
            } else if let Some(r) = strip_prefix_ci(folder, r"C:\Program Files") {
                ("%ProgramFiles%", r)
            } else {
                // A per-user install: C:\Users\<user>\AppData\Local\Programs\...
                // Searched in the folder, not the whole item, so the slice below stays inside
                // it (a file named Programs* in AppData\Local must not reach past its end).
                // `folder` is a prefix of the item, so `lower` cut to its length is `folder`
                // lowercased.
                if !lower.starts_with(r"c:\users\") {
                    return None;
                }
                let at = lower[..folder.len()].find(r"\appdata\local\programs")?;
                (
                    "%LOCALAPPDATA%\\Programs",
                    &folder[at + r"\appdata\local\programs".len()..],
                )
            };
            let file_lower = file.to_ascii_lowercase();
            if !lower.ends_with(".exe") || skip.iter().any(|s| file_lower.contains(s)) {
                return None;
            }
            let mut parts = e.detail.split('|');
            let size: u64 = parts.next()?.parse().ok()?;
            let version = parts.nth(1).filter(|v| *v != "0.0.0.0").map(str::to_string);
            Some((size, format!("{var}{rest}"), file.to_string(), version))
        })
        .max_by_key(|(size, ..)| *size);
    if let Some((_, path, file, version)) = program {
        let title = match &version {
            Some(v) => format!("Program {file} version {v}"),
            None => format!("Program {file}"),
        };
        let check = if version.is_some() {
            FileCheck::Version(VersionOp::GreaterThanOrEqual)
        } else {
            FileCheck::Exists
        };
        out.push(DetectionSuggestion {
            title,
            rule: DetectionRule::File {
                path,
                file,
                check,
                value: version,
                wow6432: false,
            },
        });
    }
    out
}

/// The detection rule for an uninstall entry: the product code and version for an MSI, else
/// the key's DisplayVersion (a per-user key as HKCU, the 32-bit view through `wow6432`).
pub fn uninstall_rule(u: &UninstallEntry) -> DetectionRule {
    let key = u.key.as_str();
    if u.msi {
        return DetectionRule::Msi {
            product_code: key.rsplit('\\').next().unwrap_or_default().to_string(),
            version: Some(u.display_version.clone()),
            op: VersionOp::GreaterThanOrEqual,
        };
    }
    let (hive, rest) = key.split_once('\\').unwrap_or(("HKLM", key));
    let (hive, rest) = match hive {
        // A per-user install: HKU\<sid>\Software\... is HKCU for that user.
        "HKU" => ("HKCU", rest.split_once('\\').map_or(rest, |(_, r)| r)),
        h => (h, rest),
    };
    let wow = rest
        .to_ascii_lowercase()
        .starts_with(r"software\wow6432node\");
    let rest = if wow {
        format!(r"SOFTWARE\{}", &rest[r"software\wow6432node\".len()..])
    } else {
        rest.to_string()
    };
    // A version written as dotted numbers compares as one; anything else ("v1.18.4") only as
    // the same text.
    let dotted = u
        .display_version
        .split('.')
        .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()));
    DetectionRule::Registry {
        hive: hive.into(),
        key: rest,
        value: Some("DisplayVersion".into()),
        check: if dotted {
            RegistryCheck::Version(VersionOp::GreaterThanOrEqual)
        } else {
            RegistryCheck::StringEquals
        },
        data: Some(u.display_version.clone()),
        wow6432: wow,
    }
}

fn strip_prefix_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let head = s.get(..prefix.len())?;
    let rest = &s[prefix.len()..];
    (head.eq_ignore_ascii_case(prefix) && (rest.is_empty() || rest.starts_with('\\')))
        .then_some(rest)
}

/// Registry data as `reg export` writes a string: `"25.01"` to `25.01`; other kinds as
/// they are (`dword:00000001`).
fn unquote(data: &str) -> String {
    match data.strip_prefix('"').and_then(|d| d.strip_suffix('"')) {
        Some(inner) => inner.replace("\\\"", "\"").replace("\\\\", "\\"),
        None => data.to_string(),
    }
}

/// Applies `ignore` to a footprint already built, as recorded: a line the patterns cover
/// goes, with what it stood for. An uninstall with nothing left becomes clean.
pub fn refilter(fp: &mut Footprint, ignore: &Ignore) {
    let mut dropped: BTreeMap<Category, u32> = BTreeMap::new();
    fp.lines.retain(|l| {
        let entry = Entry {
            change: l.change,
            kind: match l.category {
                Category::Files | Category::Shortcuts => 'F',
                Category::Registry | Category::UninstallEntries => 'R',
                Category::Services => 'S',
                Category::Tasks => 'T',
                Category::Firewall => 'W',
                Category::Environment => 'E',
            },
            item: l.item.clone(),
            detail: String::new(),
        };
        let gone = ignore.matches(&entry);
        if gone {
            *dropped.entry(l.category).or_default() += 1 + l.children;
        }
        !gone
    });
    for (c, n) in &mut fp.counts {
        let d = dropped.get(c).copied().unwrap_or(0).min(*n);
        *n -= d;
        fp.total = fp.total.saturating_sub(d);
        fp.ignored += d;
    }
    fp.counts.retain(|(_, n)| *n > 0);
    if fp.verdict == Verdict::LeftBehind && fp.lines.is_empty() && fp.more == 0 {
        fp.verdict = Verdict::Clean;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIFF: &str = "+\tD\tC:\\Program Files\\7-Zip\t\n\
+\tF\tC:\\Program Files\\7-Zip\\7z.exe\t1|2\n\
+\tD\tC:\\Program Files\\7-Zip\\Lang\t\n\
+\tF\tC:\\Program Files\\7-Zip\\Lang\\sv.txt\t1|2\n\
+\tF\tC:\\ProgramData\\Microsoft\\Windows\\Start Menu\\Programs\\7-Zip\\7-Zip File Manager.lnk\t1|2\n\
+\tR\tHKLM\\SOFTWARE\\7-Zip|\t\n\
+\tR\tHKLM\\SOFTWARE\\7-Zip|\"Path\"\t\"C:\\\\Program Files\\\\7-Zip\\\\\"\n\
+\tR\tHKLM\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{23170F69}|\t\n\
+\tR\tHKLM\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{23170F69}|\"DisplayVersion\"\t\"25.01\"\n\
~\tR\tHKLM\\SOFTWARE\\Microsoft\\Wbem\\CIMOM|\"Merger Release Threshold\"\tdword:00000005\n\
+\tF\tC:\\ProgramData\\Microsoft\\Network\\Downloader\\qmgr.db\t1|2\n\
~\tS\tBITS\tx|Auto\n\
+\tS\t7zService\tC:\\x.exe|Auto\n";

    #[test]
    fn records_are_read_and_registry_names_unquoted() {
        let e = parse(DIFF);
        assert_eq!(e.len(), 13);
        assert_eq!(e[6].item, r"HKLM\SOFTWARE\7-Zip|Path");
        assert_eq!(e[5].item, r"HKLM\SOFTWARE\7-Zip");
        assert_eq!(e[4].category(), Category::Shortcuts);
        assert_eq!(e[8].category(), Category::UninstallEntries);
        assert_eq!(registry_item("K|@"), "K|(Default)");
        assert_eq!(registry_item(r#"K|"a\"b\\c""#), r#"K|a"b\c"#);
    }

    #[test]
    fn noise_is_ignored_and_new_trees_fold() {
        let fp = build(&parse(DIFF), &Ignore::builtin(), false);
        assert_eq!(fp.verdict, Verdict::Changes);
        assert_eq!(fp.ignored, 3, "{fp:#?}");
        let items: Vec<(&str, u32)> = fp
            .lines
            .iter()
            .map(|l| (l.item.as_str(), l.children))
            .collect();
        assert_eq!(
            items,
            vec![
                (
                    r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{23170F69}",
                    1
                ),
                (
                    r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\7-Zip\7-Zip File Manager.lnk",
                    0
                ),
                (r"C:\Program Files\7-Zip", 3),
                (r"HKLM\SOFTWARE\7-Zip", 1),
                ("7zService", 0),
            ]
        );
        assert_eq!(fp.total, 10);
    }

    #[test]
    fn the_cap_keeps_services_tasks_and_firewall_rules() {
        let line = |category, item: String| FootprintLine {
            change: Change::Added,
            category,
            item,
            detail: String::new(),
            children: 0,
        };
        let mut lines: Vec<FootprintLine> = (0..MAX_LINES + 50)
            .map(|i| line(Category::Files, format!("C:/x/{i}")))
            .collect();
        lines.push(line(Category::Services, "AppUpdater".into()));
        lines.push(line(Category::Tasks, "/AppUpdate".into()));
        lines.push(line(Category::Firewall, "App-In".into()));
        let (kept, more) = cap(lines);
        assert_eq!(kept.len(), MAX_LINES);
        assert_eq!(more, 53);
        assert_eq!(kept[MAX_LINES - 3].item, "AppUpdater");
        assert_eq!(kept[MAX_LINES - 1].item, "App-In");
        // Under the cap nothing is left out.
        let (kept, more) = cap(vec![line(Category::Files, "a".into())]);
        assert_eq!((kept.len(), more), (1, 0));
    }

    #[test]
    fn srum_telemetry_is_noise() {
        let e = parse(
            "~\tR\tHKLM\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\SRUM\\Telemetry|LastLongTermEventTime\tqword:1\n",
        );
        assert_eq!(e.len(), 1);
        assert!(Ignore::builtin().matches(&e[0]), "{:?}", e[0].item);
    }

    #[test]
    fn an_uninstall_is_judged() {
        let ignore = Ignore::builtin();
        let noise = "~\tR\tHKLM\\SOFTWARE\\Microsoft\\Wbem\\CIMOM|\"X\"\tdword:1\n";
        assert_eq!(build(&parse(noise), &ignore, true).verdict, Verdict::Clean);
        let left = "+\tF\tC:\\ProgramData\\Leftover\\x.txt\t1|2\n";
        let mut fp = build(&parse(left), &ignore, true);
        assert_eq!(fp.verdict, Verdict::LeftBehind);
        assert_eq!(fp.lines.len(), 1);

        // "Ignore this" on the line makes the recorded run clean.
        let mut more = Ignore::default();
        more.add_pattern(&fp.lines[0].ignore_pattern());
        assert_eq!(
            fp.lines[0].ignore_pattern(),
            r"file:C:\ProgramData\Leftover\x.txt"
        );
        refilter(&mut fp, &more);
        assert_eq!(fp.verdict, Verdict::Clean);
        assert_eq!(fp.total, 0);
        assert!(fp.counts.is_empty());
    }

    #[test]
    fn an_install_suggests_detection() {
        let text = "+\tR\tHKLM\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{23170F69-40C1-2702-2501-000001000000}|\t\n\
+\tR\tHKLM\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{23170F69-40C1-2702-2501-000001000000}|\"DisplayVersion\"\t\"25.01.00.0\"\n\
+\tR\tHKLM\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{23170F69-40C1-2702-2501-000001000000}|\"DisplayName\"\t\"7-Zip 25.01 (x64 edition)\"\n\
+\tR\tHKLM\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{23170F69-40C1-2702-2501-000001000000}|\"WindowsInstaller\"\tdword:00000001\n\
+\tR\tHKLM\\SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Tool|\"DisplayVersion\"\t\"2.0\"\n\
+\tR\tHKU\\S-1-5-21-1\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Mine|\"DisplayVersion\"\t\"3.1\"\n\
+\tF\tC:\\Program Files\\7-Zip\\7z.exe\t500|1|25.1.0.0\n\
+\tF\tC:\\Program Files\\7-Zip\\7zFM.exe\t900|1|25.1.0.0\n\
+\tF\tC:\\Program Files\\7-Zip\\Uninstall.exe\t9000|1|25.1.0.0\n\
+\tF\tC:\\Program Files\\7-Zip\\7z.dll\t99999|1\n";
        let s = suggest_detection(&parse(text));
        assert_eq!(s.len(), 4, "{s:#?}");
        assert_eq!(
            s[0].title,
            "Uninstall entry 7-Zip 25.01 (x64 edition) 25.01.00.0"
        );
        assert_eq!(
            s[0].rule,
            DetectionRule::Msi {
                product_code: "{23170F69-40C1-2702-2501-000001000000}".into(),
                version: Some("25.01.00.0".into()),
                op: VersionOp::GreaterThanOrEqual,
            }
        );
        let DetectionRule::Registry {
            hive, key, wow6432, ..
        } = &s[1].rule
        else {
            panic!("{:?}", s[1].rule)
        };
        assert_eq!((hive.as_str(), *wow6432), ("HKLM", true));
        assert_eq!(
            key,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Tool"
        );
        let DetectionRule::Registry { hive, key, .. } = &s[2].rule else {
            panic!()
        };
        assert_eq!(hive, "HKCU");
        assert_eq!(
            key,
            r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Mine"
        );
        assert_eq!(
            s[3].rule,
            DetectionRule::File {
                path: r"%ProgramFiles%\7-Zip".into(),
                file: "7zFM.exe".into(),
                check: FileCheck::Version(VersionOp::GreaterThanOrEqual),
                value: Some("25.1.0.0".into()),
                wow6432: false,
            }
        );
    }

    /// A file named Programs* right in AppData\Local is no per-user program, and its name
    /// never takes the folder slice past its end.
    #[test]
    fn a_programs_file_in_local_app_data_is_no_program() {
        let text = "+\tF\tC:\\Users\\WDAGUtilityAccount\\AppData\\Local\\Programs.tmp\t500|1\n\
+\tF\tC:\\Users\\WDAGUtilityAccount\\AppData\\Local\\Programs.exe\t500|1|1.0.0.0\n\
+\tF\tC:\\Users\\WDAGUtilityAccount\\AppData\\Local\\Programs\\App\\app.exe\t100|1|2.0.0.0\n";
        let s = suggest_detection(&parse(text));
        assert_eq!(s.len(), 1, "{s:#?}");
        assert_eq!(
            s[0].rule,
            DetectionRule::File {
                path: r"%LOCALAPPDATA%\Programs\App".into(),
                file: "app.exe".into(),
                check: FileCheck::Version(VersionOp::GreaterThanOrEqual),
                value: Some("2.0.0.0".into()),
                wow6432: false,
            }
        );
    }

    #[test]
    fn windows_own_com_classes_are_noise() {
        let text = "+\tR\tHKLM\\SOFTWARE\\Classes\\CLSID\\{AAFF6BF3}|\t\n\
+\tR\tHKLM\\SOFTWARE\\Classes\\CLSID\\{AAFF6BF3}|\"AppID\"\t\"{02008A6A}\"\n\
+\tR\tHKLM\\SOFTWARE\\Classes\\CLSID\\{23170F69}|\t\n\
+\tR\tHKLM\\SOFTWARE\\Classes\\CLSID\\{23170F69}|\"AppID\"\t\"{1}\"\n\
+\tR\tHKLM\\SOFTWARE\\Classes\\CLSID\\{23170F69}\\InprocServer32|\t\n\
-\tR\tHKLM\\SOFTWARE\\Classes\\CLSID\\{8F37F09E}|\t\n\
-\tR\tHKLM\\SOFTWARE\\Classes\\CLSID\\{8F37F09E}|\"AppID\"\t\"{3FF9979F}\"\n";
        let fp = build(&parse(text), &Ignore::default(), true);
        assert_eq!(fp.ignored, 4);
        assert_eq!(fp.lines.len(), 1);
        assert_eq!(fp.lines[0].item, r"HKLM\SOFTWARE\Classes\CLSID\{23170F69}");
    }

    #[test]
    fn uninstall_entries_become_rules() {
        let text = "+\tR\tHKLM\\SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\MakeMKV|\"DisplayName\"\t\"MakeMKV v1.18.4\"\n\
+\tR\tHKLM\\SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\MakeMKV|\"DisplayVersion\"\t\"v1.18.4\"\n\
+\tR\tHKLM\\SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\MakeMKV|\"UninstallString\"\t\"C:\\\\x\\\\uninst.exe\"\n\
+\tR\tHKU\\S-1-5-21-1\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Code_is1|\"DisplayName\"\t\"Microsoft Visual Studio Code (User)\"\n\
+\tR\tHKU\\S-1-5-21-1\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Code_is1|\"DisplayVersion\"\t\"1.141.2\"\n";
        let entries = uninstall_entries(&parse(text));
        assert_eq!(entries.len(), 2);
        let mkv = entries
            .iter()
            .find(|u| u.display_name.starts_with("MakeMKV"))
            .unwrap();
        assert_eq!(mkv.uninstall_string.as_deref(), Some(r"C:\x\uninst.exe"));
        match uninstall_rule(mkv) {
            DetectionRule::Registry {
                key,
                check,
                wow6432,
                ..
            } => {
                assert_eq!(
                    key,
                    r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\MakeMKV"
                );
                assert_eq!(check, RegistryCheck::StringEquals);
                assert!(wow6432);
            }
            other => panic!("{other:?}"),
        }
        let code = entries
            .iter()
            .find(|u| u.display_name.contains("Code"))
            .unwrap();
        match uninstall_rule(code) {
            DetectionRule::Registry { hive, check, .. } => {
                assert_eq!(hive, "HKCU");
                assert_eq!(check, RegistryCheck::Version(VersionOp::GreaterThanOrEqual));
            }
            other => panic!("{other:?}"),
        }
    }

    /// What an empty sandbox changed on its own in 10 minutes, with and without network and
    /// desktop (tools\Measure-SandboxNoise.ps1, values cut short): all of it is noise.
    #[test]
    fn measured_sandbox_noise_is_ignored() {
        let text = include_str!("../testdata/sandbox-noise.tsv");
        let fp = build(&parse(text), &Ignore::builtin(), true);
        assert_eq!(fp.verdict, Verdict::Clean, "{:#?}", fp.lines);
        assert!(fp.ignored > 2000);
    }

    /// What packages leave behind is never taken for noise.
    #[test]
    fn package_leftovers_are_never_noise() {
        let text = "+\tF\tC:\\Program Files\\Vendor\\app.exe\t1|2\n\
+\tF\tC:\\ProgramData\\Vendor\\settings.ini\t1|2\n\
+\tF\tC:\\Users\\Public\\Desktop\\App.lnk\t1|2\n\
+\tR\tHKLM\\SOFTWARE\\Vendor\\App|\t\n\
+\tR\tHKLM\\SOFTWARE\\WOW6432Node\\Vendor\\App|\t\n\
+\tR\tHKLM\\SOFTWARE\\Classes\\.xyz|\t\n\
+\tR\tHKLM\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\App|\t\n\
+\tR\tHKLM\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Run|\"App\"\t\"C:\\\\x.exe\"\n\
+\tR\tHKLM\\SYSTEM\\CurrentControlSet\\Services\\AppSvc|\t\n\
+\tR\tHKU\\S-1-5-21-1\\Software\\Vendor\\App|\t\n\
+\tS\tAppSvc\tC:\\x.exe|Auto\n\
+\tT\t\\Vendor\\Updater\tReady\n\
+\tW\tApp-In\tApp|True|Inbound|Allow\n\
+\tE\tAPP_HOME\tC:\\x\n\
-\tR\tHKLM\\SOFTWARE\\Classes\\CLSID\\{1}|\t\n\
-\tR\tHKLM\\SOFTWARE\\Classes\\CLSID\\{1}|\"AppID\"\t\"{2}\"\n\
-\tR\tHKLM\\SOFTWARE\\Classes\\CLSID\\{1}\\InprocServer32|\t\n";
        let fp = build(&parse(text), &Ignore::builtin(), true);
        assert_eq!(fp.ignored, 0, "{fp:#?}");
        assert_eq!(fp.verdict, Verdict::LeftBehind);
    }

    /// Replays a real difference when one is given: ADTWRAP_FOOTPRINT=<path to n-start.tsv>.
    #[test]
    fn replay() {
        let Some(path) = std::env::var_os("ADTWRAP_FOOTPRINT") else {
            return;
        };
        let text = std::fs::read_to_string(path).unwrap();
        let fp = build(&parse(&text), &Ignore::builtin(), true);
        for l in &fp.lines {
            println!(
                "{} {:?} {} ({})",
                l.change.sign(),
                l.category,
                l.item,
                l.children
            );
        }
        println!("{:?}, {} ignored", fp.verdict, fp.ignored);
    }

    #[test]
    fn patterns() {
        let mut i = Ignore::default();
        i.add("# comment\nregistry:HKLM\\SOFTWARE\\Vendor\\*\nservice:Spooler\nC:\\Data\\*.log\n");
        let e = |kind, item: &str| Entry {
            change: Change::Added,
            kind,
            item: item.into(),
            detail: String::new(),
        };
        assert!(i.matches(&e('R', r"HKLM\SOFTWARE\Vendor")));
        assert!(i.matches(&e('R', r"hklm\software\vendor|Value")));
        assert!(i.matches(&e('R', r"HKLM\SOFTWARE\Vendor\Sub|V")));
        assert!(!i.matches(&e('R', r"HKLM\SOFTWARE\VendorX")));
        assert!(!i.matches(&e('F', r"HKLM\SOFTWARE\Vendor")));
        assert!(i.matches(&e('S', "spooler")));
        assert!(!i.matches(&e('T', "Spooler")));
        assert!(i.matches(&e('F', r"C:\Data\sub\a.log")));
        assert!(!i.matches(&e('F', r"C:\Data\a.txt")));
    }
}
