//! Prints what adtwrap reads from installers: `cargo run -p adtwrap-inspect --example inspect -- <files>`

fn main() {
    for arg in std::env::args().skip(1) {
        match adtwrap_inspect::inspect(std::path::Path::new(&arg)) {
            Ok(info) => {
                let p = adtwrap_inspect::suggest(&info);
                println!(
                    "{}\n  kind={:?} arch={:?} framework={:?}\n  name={:?} version={:?} vendor={:?}\n  code={:?} signer={:?} icon={}\n  -> {} {} {} | install={:?}\n  notes={:?}\n",
                    info.file_name,
                    info.kind,
                    info.arch,
                    info.framework.map(|f| f.name),
                    info.product_name,
                    info.product_version,
                    info.manufacturer,
                    info.product_code,
                    info.signature.as_ref().map(|s| (s.valid, s.signer.clone())),
                    info.icon_png.as_ref().map_or(0, Vec::len),
                    p.project.app.vendor,
                    p.project.app.name,
                    p.project.app.version,
                    p.project.install.first().map(|a| &a.params),
                    info.notes
                );
            }
            Err(e) => println!("{arg}: {e}\n"),
        }
    }
}
