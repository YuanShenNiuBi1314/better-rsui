//! Data-template demo: 1 000 rows rendered from a list value.
use better_rsui::{AppBuilder, Value};

fn rows(count: usize) -> Value {
    let titles = [
        "disk pressure",
        "auth retries",
        "catalog sync",
        "index rebuild",
        "gateway latency",
        "queue backlog",
    ];
    let states = [
        ("open", "danger"),
        ("review", "warning"),
        ("done", "success"),
    ];
    let owners = ["ziyi", "lin", "chen", "wang"];
    Value::list((0..count).map(|index| {
        let (state, tone) = states[index % states.len()];
        Value::map([
            ("id", Value::Text(format!("#{:04}", 4182 - index))),
            (
                "title",
                Value::Text(titles[index % titles.len()].to_owned()),
            ),
            ("state", Value::Text(state.to_owned())),
            ("tone", Value::Text(tone.to_owned())),
            (
                "owner",
                Value::Text(owners[index % owners.len()].to_owned()),
            ),
        ])
    }))
}

fn main() -> better_rsui::Result<()> {
    AppBuilder::from_file("examples/table.xml")?
        .with_state("rows", rows(1_000))
        .with_state("picked", "-")
        .launch()
}
