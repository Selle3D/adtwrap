fn main() {
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        return;
    }
    // Windows looks for adtwrap.exe's own DLL imports in System32 only, never next to the
    // exe, where a planted bcrypt.dll or winhttp.dll would otherwise be loaded.
    println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    // The manifest pins cryptbase.dll, which Windows loads through a forwarder before main.
    let manifest =
        std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").expect("manifest dir"))
            .join("adtwrap.manifest");
    println!("cargo:rerun-if-changed={}", manifest.display());
    println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
    println!(
        "cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}",
        manifest.display()
    );
    // The product name and version in the file's properties, which code signing checks.
    println!("cargo:rerun-if-changed=adtwrap.rc");
    let part = |name: &str| std::env::var(name).expect("package version");
    embed_resource::compile(
        "adtwrap.rc",
        [
            format!(
                "VERSION_NUMBERS={},{},{},0",
                part("CARGO_PKG_VERSION_MAJOR"),
                part("CARGO_PKG_VERSION_MINOR"),
                part("CARGO_PKG_VERSION_PATCH")
            ),
            format!("VERSION_TEXT=\"{}\"", part("CARGO_PKG_VERSION")),
        ],
    )
    .manifest_required()
    .expect("adtwrap.rc");
}
