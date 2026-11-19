//! What a security review asks of a build: every installer in `Files` with its SHA-256 and
//! who signed it, and warnings for an installer nothing vouches for.

use std::path::Path;

use adtwrap_gen::docs::InstallerFile;
use adtwrap_types::{Diagnostic, Project};

use crate::{Result, io};

/// Files that install something: what a review wants a hash and a signer of.
const KINDS: &[&str] = &[
    "msi",
    "msp",
    "exe",
    "msix",
    "msixbundle",
    "appx",
    "appxbundle",
];

/// The installers in `root\Files` and its folders, in name order.
pub fn installer_files(root: &Path) -> Result<Vec<InstallerFile>> {
    let files = root.join(adtwrap_core::FILES_DIR);
    let mut out = Vec::new();
    for e in walkdir::WalkDir::new(&files)
        .into_iter()
        .filter_map(std::result::Result::ok)
        .filter(|e| e.file_type().is_file())
    {
        let ext = e
            .path()
            .extension()
            .map(|x| x.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        if !KINDS.contains(&ext.as_str()) {
            continue;
        }
        let rel = e.path().strip_prefix(&files).unwrap_or(e.path());
        let sig = adtwrap_inspect::verify_signature(e.path());
        out.push(InstallerFile {
            file: rel.display().to_string(),
            sha256: adtwrap_inspect::sha256_file(e.path()).map_err(io(e.path()))?,
            signer: sig.as_ref().and_then(|s| s.signer.clone()),
            signature: match &sig {
                None => "not signed".into(),
                Some(s) if s.valid => "valid".into(),
                Some(s) => format!("not valid: {}", s.status),
            },
        });
    }
    out.sort_by_key(|f| f.file.to_ascii_lowercase());
    Ok(out)
}

/// An installer that is not signed, whose signature is not valid, or that is not the file
/// read when it was imported.
pub fn checks(project: &Project, installers: &[InstallerFile]) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    for f in installers {
        if f.signature == "not signed" {
            out.push(Diagnostic::warning(
                "source",
                format!(
                    "Files\\{} is not signed: nothing vouches for who made it or that it is unchanged",
                    f.file
                ),
            ));
        } else if f.signature != "valid" {
            out.push(Diagnostic::warning(
                "source",
                format!("Files\\{} has a signature that is {}", f.file, f.signature),
            ));
        }
        if let Some(src) = &project.source
            && src.file.eq_ignore_ascii_case(&f.file)
            && let Some(read) = &src.sha256
            && !read.eq_ignore_ascii_case(&f.sha256)
        {
            out.push(Diagnostic::warning(
                "source",
                format!(
                    "Files\\{} is not the file read at import: its SHA-256 differs from the one recorded in [source]; import it again if the change is meant",
                    f.file
                ),
            ));
        }
    }
    out
}

/// A note when the new installer is signed by someone else than the one it replaces, or
/// not signed where the old one was.
pub fn signer_change(old: Option<&str>, new: Option<&str>) -> Option<String> {
    match (old, new) {
        (Some(o), Some(n)) if !o.eq_ignore_ascii_case(n) => Some(format!(
            "the new installer is signed by {n}, the previous one by {o}: check that the publisher is the one you expect"
        )),
        (Some(o), None) => Some(format!(
            "the new installer has no valid signature; the previous one was signed by {o}"
        )),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use adtwrap_types::{App, SourceInfo};

    fn file(name: &str, signature: &str, sha: &str) -> InstallerFile {
        InstallerFile {
            file: name.into(),
            sha256: sha.into(),
            signer: None,
            signature: signature.into(),
        }
    }

    #[test]
    fn unsigned_invalid_and_changed_installers_are_named() {
        let mut p = Project::new(App::new("V", "App", "1.0"));
        p.source = Some(SourceInfo {
            file: "app.msi".into(),
            sha256: Some("AAAA".into()),
            ..Default::default()
        });
        let d = checks(
            &p,
            &[
                file("app.msi", "valid", "bbbb"),
                file("tool.exe", "not signed", "cc"),
                file(
                    "x64\\other.exe",
                    "not valid: the digest does not match",
                    "dd",
                ),
            ],
        );
        let text: Vec<String> = d.iter().map(|d| d.message.clone()).collect();
        assert_eq!(text.len(), 3, "{text:?}");
        assert!(text[0].contains("app.msi is not the file read at import"));
        assert!(text[1].contains("tool.exe is not signed"));
        assert!(text[2].contains("x64\\other.exe has a signature that is not valid"));
        assert!(d.iter().all(|d| !d.is_error() && d.location == "source"));
        // The same hash, in another case, is the same file.
        assert!(checks(&p, &[file("APP.msi", "valid", "aaaa")]).is_empty());
    }

    #[test]
    fn a_new_signer_is_pointed_out() {
        assert!(signer_change(Some("Igor Pavlov"), Some("igor pavlov")).is_none());
        assert!(signer_change(None, Some("Igor Pavlov")).is_none());
        assert!(signer_change(None, None).is_none());
        assert!(
            signer_change(Some("Igor Pavlov"), Some("Someone Else"))
                .unwrap()
                .contains("signed by Someone Else, the previous one by Igor Pavlov")
        );
        assert!(
            signer_change(Some("Igor Pavlov"), None)
                .unwrap()
                .contains("no valid signature")
        );
    }

    #[test]
    fn installers_in_files_are_hashed_and_checked() {
        let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata");
        let tmp = tempfile::tempdir().unwrap();
        let files = tmp.path().join(adtwrap_core::FILES_DIR);
        std::fs::create_dir_all(files.join("x64")).unwrap();
        std::fs::copy(
            data.join("7z2409-x64.msi"),
            files.join("x64\\7z2409-x64.msi"),
        )
        .unwrap();
        std::fs::write(files.join("readme.txt"), "not an installer").unwrap();
        std::fs::write(files.join("setup.exe"), "MZ not really").unwrap();
        let found = installer_files(tmp.path()).unwrap();
        assert_eq!(found.len(), 2, "{found:?}");
        assert_eq!(found[0].file, "setup.exe");
        assert_eq!(found[0].signature, "not signed");
        assert_eq!(found[1].file, "x64\\7z2409-x64.msi");
        assert_eq!(found[1].sha256.len(), 64);
        assert_eq!(
            found[1].sha256,
            adtwrap_inspect::sha256_file(&data.join("7z2409-x64.msi")).unwrap()
        );
    }
}
