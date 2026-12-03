use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

fn main() {
    pses_manifest();
    // Windows looks for the window's own DLL imports in System32 only, never next to the
    // exe, where a planted bcrypt.dll, dwmapi.dll or version.dll would otherwise be loaded.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    }
    println!("cargo:rerun-if-changed=adtwrap-gui.manifest");
    let windows =
        tauri_build::WindowsAttributes::new().app_manifest(include_str!("adtwrap-gui.manifest"));
    tauri_build::try_build(tauri_build::Attributes::new().windows_attributes(windows))
        .expect("tauri build")
}

/// Writes `pses_manifest.rs` to OUT_DIR: the SHA-256 of every file in the PSES folder
/// (tools\Get-Pses.ps1), so the window starts PSES only from a tree exactly as built. With
/// no folder the list is empty and PSES is never started.
fn pses_manifest() {
    let root =
        PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("manifest dir")).join("pses");
    println!("cargo:rerun-if-changed={}", root.display());
    let mut files = Vec::new();
    if root.is_dir() {
        walk(&root, &root, &mut files);
    }
    files.sort();
    let mut out = String::from("pub static PSES_MANIFEST: &[(&str, &str)] = &[\n");
    for (rel, hash) in &files {
        out.push_str(&format!("    ({rel:?}, {hash:?}),\n"));
    }
    out.push_str("];\n");
    let dest =
        PathBuf::from(std::env::var_os("OUT_DIR").expect("out dir")).join("pses_manifest.rs");
    std::fs::write(&dest, out).expect("write pses_manifest.rs");
}

fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, String)>) {
    for entry in std::fs::read_dir(dir).expect("read pses") {
        let entry = entry.expect("read pses");
        let ty = entry.file_type().expect("read pses");
        let path = entry.path();
        assert!(!ty.is_symlink(), "{} is a link", path.display());
        if ty.is_dir() {
            walk(root, &path, out);
        } else {
            let bytes = std::fs::read(&path).expect("read pses file");
            let hash: String = Sha256::digest(&bytes)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            out.push((key(path.strip_prefix(root).expect("inside pses")), hash));
        }
    }
}

/// The same key as `lsp::key`: `/`-separated and lower case, as Windows paths compare.
fn key(rel: &Path) -> String {
    rel.components()
        .map(|c| c.as_os_str().to_string_lossy().to_lowercase())
        .collect::<Vec<_>>()
        .join("/")
}
