//! What a reviewer's signature may be put on: a build that is what the project, the company's
//! templates and the verified toolkit give, made again on the reviewer's own computer. The
//! packager can write in `Release` and in its manifest, so that the two agree says nothing;
//! a file that is not the project's is found here, before the approval is signed.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use adtwrap_core::ProjectDir;
use adtwrap_gen::ScriptOptions;
use adtwrap_workspace::{Company, PackagePath, Settings};

use crate::build::ManifestFile;
use crate::publish::{BuiltManifest, is_powershell, manifest_key, without_signature};
use crate::{Env, Error, Result, io};

/// How many files a message names.
const NAMED: usize = 8;

#[derive(serde::Deserialize)]
struct Built {
    #[serde(default)]
    generator: String,
    #[serde(default)]
    built: String,
    psadt: BuiltToolkit,
    files: Vec<ManifestFile>,
}

#[derive(serde::Deserialize)]
struct BuiltToolkit {
    version: String,
}

/// What a build is compared with the project for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum For {
    Approval,
    /// A test on this computer, where the package runs with administrator rights.
    LocalTest,
}

/// Refuses a build whose files, as `manifest` lists them, are not those a build of the
/// project gives now. A script the company signed is compared without its signature block.
pub(crate) fn compare(
    settings: &Settings,
    company: &Company,
    pd: &ProjectDir,
    package: &PackagePath,
    manifest: &BuiltManifest,
    env: &Env,
    purpose: For,
) -> Result<()> {
    let (before, cannot) = match purpose {
        For::Approval => ("approving it", "cannot be approved"),
        For::LocalTest => ("testing it on this computer", "is not run on this computer"),
    };
    let built: Built = serde_json::from_str(&manifest.text).map_err(|e| {
        Error::Other(format!(
            "{} cannot be read ({e}). Build the package again first.",
            manifest.path.display()
        ))
    })?;
    // Both are written into the script. They are the manifest's word, so they are only used
    // when they can be nothing but what a build writes.
    if built.generator != env.generator {
        return Err(Error::Other(format!(
            "the package was built with {}, and this is {}; build it again with the same version before {before}",
            one_line(&built.generator),
            env.generator
        )));
    }
    if !is_date(&built.built) {
        return Err(Error::Other(
            "the build does not say when it was made. Build the package again first.".into(),
        ));
    }

    let mut settings = crate::effective(settings, company);
    settings
        .psadt
        .default_version
        .clone_from(&built.psadt.version);
    let toolkit = adtwrap_psadt::acquire(
        &built.psadt.version,
        crate::build::source(settings.psadt.source),
        &crate::cache_dir(&settings),
        &env.date,
    )?;
    let catalog = crate::catalog_for(&settings, company, Some(&pd.project));
    let dir = crate::publish::private_dir("adtwrap-review-")?;
    let release = dir.path().join("PSADT");
    let mut none = |_: &str| {};
    crate::build::generate(
        company,
        pd,
        &catalog,
        &toolkit,
        &ScriptOptions {
            date: &built.built,
            generator: &built.generator,
        },
        &adtwrap_core::Inside::new(dir.path()),
        &release,
        &mut Vec::new(),
        &mut none,
    )?;

    // Where each file of the release comes from. The project's own are not copied, only read.
    let mut expected: BTreeMap<String, (String, PathBuf)> = BTreeMap::new();
    let mut add = |rel: &Path, from: PathBuf| {
        let rel = rel.display().to_string();
        expected.insert(manifest_key(&rel), (rel, from));
    };
    for e in walkdir::WalkDir::new(&release) {
        let e = e.map_err(|e| Error::Other(e.to_string()))?;
        if e.file_type().is_file() {
            let rel = e
                .path()
                .strip_prefix(&release)
                .expect("under the walk root");
            add(rel, e.path().to_path_buf());
        }
    }
    for (rel, from) in crate::build::project_files(pd)? {
        add(&rel, from);
    }
    if let Some((rel, text)) = crate::build::per_user_stub(&pd.project, &built.generator) {
        let at = dir.path().join("stub.ps1");
        crate::build::write_text(&at, &text)?;
        add(&rel, at);
    }

    let (mut changed, mut extra) = (Vec::new(), Vec::new());
    for f in &built.files {
        let Some((_, from)) = expected.remove(&manifest_key(&f.path)) else {
            extra.push(one_line(&f.path));
            continue;
        };
        let want = f.sha256.as_deref().unwrap_or_default();
        let ours = adtwrap_inspect::sha256_file(&from).map_err(io(&from))?;
        if !ours.eq_ignore_ascii_case(want)
            && !(is_powershell(&from) && same_but_signed(&from, package, &f.path, want)?)
        {
            changed.push(one_line(&f.path));
        }
    }
    let missing: Vec<String> = expected.into_values().map(|(rel, _)| rel).collect();
    let said: Vec<String> = [
        ("changed", changed),
        ("not from the project", extra),
        ("missing", missing),
    ]
    .into_iter()
    .filter(|(_, files)| !files.is_empty())
    .map(|(what, files)| {
        let more = files.len().saturating_sub(NAMED);
        let mut names = files[..files.len().min(NAMED)].join(", ");
        if more > 0 {
            names.push_str(&format!(" and {more} more"));
        }
        format!("{what}: {names}")
    })
    .collect();
    if said.is_empty() {
        Ok(())
    } else {
        Err(Error::Other(format!(
            "the build is not what the project gives, so it {cannot}. {}. If the project or the company's templates changed since, build the package again; otherwise find out who changed the release.",
            said.join("; ")
        )))
    }
}

/// Whether the release's file at `rel`, whose SHA-256 is `want`, is the one at `ours` with
/// another signature block, or with one.
fn same_but_signed(ours: &Path, package: &PackagePath, rel: &str, want: &str) -> Result<bool> {
    let Some(theirs) = adtwrap_core::join_inside(&package.release_psadt(), rel) else {
        return Ok(false);
    };
    let theirs = std::fs::read(&theirs).map_err(io(&theirs))?;
    let ours = std::fs::read(ours).map_err(io(ours))?;
    Ok(crate::sha256(&theirs).eq_ignore_ascii_case(want) && unsigned(&theirs) == unsigned(&ours))
}

/// The script in `bytes` without its signature block and the line breaks at its end, which
/// signing adds to, and how it is encoded. What is not UTF-16 or UTF-8 is read byte by byte.
fn unsigned(bytes: &[u8]) -> (u8, String) {
    let utf16 = bytes
        .strip_prefix(&[0xFF, 0xFE])
        .filter(|b| b.len() % 2 == 0)
        .and_then(|b| {
            let units: Vec<u16> = b
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_le_bytes(*c))
                .collect();
            String::from_utf16(&units).ok()
        });
    let (encoding, text) = match (utf16, std::str::from_utf8(bytes)) {
        (Some(text), _) => (16, text),
        (None, Ok(text)) => (8, text.to_string()),
        (None, Err(_)) => (0, bytes.iter().map(|b| char::from(*b)).collect()),
    };
    let body = without_signature(&text).trim_end_matches(['\r', '\n']);
    (encoding, body.to_string())
}

/// `yyyy-MM-dd`, and nothing else.
fn is_date(s: &str) -> bool {
    s.len() == 10
        && s.bytes().enumerate().all(|(i, b)| match i {
            4 | 7 => b == b'-',
            _ => b.is_ascii_digit(),
        })
}

/// Text from the manifest, for a message.
fn one_line(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(200).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_signature_block_is_the_only_thing_that_may_differ() {
        const BLOCK: &str =
            "\r\n# SIG # Begin signature block\r\n# AAAA\r\n# SIG # End signature block\r\n";
        let signed = |s: &str| format!("{s}{BLOCK}").into_bytes();
        assert_eq!(unsigned(b"a\r\n"), unsigned(&signed("a\r\n")));
        assert_eq!(unsigned(b"a"), unsigned(&signed("a")));
        assert_ne!(unsigned(b"a\r\n"), unsigned(&signed("a\r\ncalc\r\n")));
        let mut after = signed("a\r\n");
        after.extend(b"calc\r\n");
        assert_ne!(unsigned(b"a\r\n"), unsigned(&after));
        // Bytes that are not UTF-8 count one by one.
        assert_ne!(unsigned(b"\xE5"), unsigned(b"\xE4"));
        assert_ne!(unsigned(b"\xE5"), unsigned("\u{e5}".as_bytes()));
        let utf16 = |s: &str| {
            let mut b = vec![0xFF, 0xFE];
            b.extend(s.encode_utf16().flat_map(u16::to_le_bytes));
            b
        };
        assert_eq!(
            unsigned(&utf16("a\r\n")),
            unsigned(&utf16(&format!("a\r\n{BLOCK}")))
        );
    }

    #[test]
    fn a_date_is_only_a_date() {
        assert!(is_date("2026-12-28"));
        for bad in [
            "",
            "2026-12-2",
            "2026-12-28\ncalc",
            "2026/12/28",
            "20261-2-28",
        ] {
            assert!(!is_date(bad), "{bad}");
        }
    }
}
