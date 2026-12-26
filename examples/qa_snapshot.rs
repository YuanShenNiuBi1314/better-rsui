//! Headless page -> PNG capture without opening a window.
//!
//! Usage: `qa_snapshot <page.xml> <out.png> [width] [height] [time_seconds] [var=value ...]`
//! Renders the page through `QaSession` (offscreen wgpu device) and writes a
//! PNG with the built-in stored-DEFLATE encoder. Useful for CI screenshots on
//! machines without a display server.

use better_rsui::engine::qa::QaSession;

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(xml_path) = args.next() else {
        eprintln!("usage: qa_snapshot <page.xml> <out.png> [width] [height] [time] [key=value ...]");
        std::process::exit(2);
    };
    let Some(png_path) = args.next() else {
        eprintln!("usage: qa_snapshot <page.xml> <out.png> [width] [height] [time] [key=value ...]");
        std::process::exit(2);
    };
    let width = args.next().and_then(|v| v.parse().ok()).unwrap_or(1180u32);
    let height = args.next().and_then(|v| v.parse().ok()).unwrap_or(784u32);
    let time = args.next().and_then(|v| v.parse::<f32>().ok());
    let xml = match std::fs::read_to_string(&xml_path) {
        Ok(xml) => xml,
        Err(error) => {
            eprintln!("qa_snapshot: cannot read {xml_path}: {error}");
            std::process::exit(1);
        }
    };
    let mut session = QaSession::new(width, height);
    if let Err(error) = session.page("main", &xml) {
        eprintln!("qa_snapshot: page rejected: {error}");
        std::process::exit(1);
    }
    for pair in args {
        if let Some((key, value)) = pair.split_once('=') {
            session.set_var(key, value);
        }
    }
    session.pin_time(time);
    let Some(snapshot) = session.snapshot() else {
        eprintln!("qa_snapshot: no headless GPU adapter available");
        std::process::exit(1);
    };
    if let Err(error) = snapshot.save_png(std::path::Path::new(&png_path)) {
        eprintln!("qa_snapshot: cannot write {png_path}: {error}");
        std::process::exit(1);
    }
    println!("qa_snapshot: wrote {png_path} ({}x{})", snapshot.width, snapshot.height);
}
