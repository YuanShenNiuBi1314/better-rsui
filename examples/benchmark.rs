//! Repeatable XML parsing microbenchmark.

use bettterrsui::Document;
use std::fmt::Write as _;
use std::hint::black_box;
use std::time::Instant;

fn main() {
    let mut xml = String::from("<Ui><Column>");
    for index in 0..500 {
        write!(
            xml,
            "<Card id=\"card{index}\"><Text>Item {index}: {{{{name}}}}</Text><Button on_click=\"open{index}\">Open</Button></Card>"
        )
        .expect("writing to a String cannot fail");
    }
    xml.push_str("</Column></Ui>");

    let iterations = 200;
    let started = Instant::now();
    for _ in 0..iterations {
        black_box(Document::parse(black_box(&xml)).unwrap());
    }
    let elapsed = started.elapsed();
    println!(
        "parsed {} large documents ({} nodes each) in {elapsed:?}; average {:?}",
        iterations,
        Document::parse(&xml).unwrap().node_count(),
        elapsed / iterations
    );
}
