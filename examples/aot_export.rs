//! Developer tool: emits an AOT Rust page module from an XML file.
//!
//! Usage: `cargo run --example aot_export --no-default-features --features engine -- <xml> <out.rs>`
//! The output defines `pub fn document() -> better_rsui::Document` and is
//! registered at runtime through `EngineApp::page_compiled`, skipping the XML
//! parser entirely.

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(input) = args.next() else {
        eprintln!("usage: aot_export <xml> <out.rs>");
        std::process::exit(2);
    };
    let Some(output) = args.next() else {
        eprintln!("usage: aot_export <xml> <out.rs>");
        std::process::exit(2);
    };
    match better_rsui::codegen::compile_file(&input) {
        Ok(source) => {
            if let Some(parent) = std::path::Path::new(&output).parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            if let Err(error) = std::fs::write(&output, source) {
                eprintln!("aot_export: cannot write {output}: {error}");
                std::process::exit(1);
            }
            println!("aot_export: wrote {output}");
        }
        Err(error) => {
            eprintln!("aot_export: {error}");
            std::process::exit(1);
        }
    }
}
