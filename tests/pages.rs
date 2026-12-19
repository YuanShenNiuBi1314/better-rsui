//! Dynamic pages: discovery, switching and hot replacement.
#![cfg(feature = "native")]

use better_rsui::egui;
use better_rsui::{Document, PageRegistry, PageView, State, Theme, XmlPage, XmlRuntime};
use std::fs;

fn write(dir: &std::path::Path, name: &str, body: &str) {
    fs::write(dir.join(name), body).unwrap();
}

fn shell() -> Document {
    Document::parse(
        r#"<Ui><Column>
            <Pages bind="page" />
        </Column></Ui>"#,
    )
    .unwrap()
}

fn run(runtime: &mut XmlRuntime) -> egui::FullOutput {
    let context = egui::Context::default();
    context.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(900.0, 600.0),
            )),
            ..Default::default()
        },
        |ui| runtime.show(ui),
    )
}

#[test]
fn a_scanned_page_is_rendered_inside_the_shell() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        "overview.xml",
        r#"<Page id="overview" title="Overview">
            <Card><Column><Text>overview body</Text></Column></Card>
        </Page>"#,
    );
    write(
        dir.path(),
        "settings.xml",
        r#"<Page id="settings" title="Settings"><Text>settings body</Text></Page>"#,
    );

    let state = State::new().with("page", "overview");
    let mut runtime = XmlRuntime::new(shell(), state, Theme::dark());
    assert_eq!(runtime.scan_pages(dir.path()).unwrap(), 2);

    let output = run(&mut runtime);
    // strip (2 buttons) + page body
    assert!(runtime.stats().rendered_nodes >= 4);
    assert_ne!(output.shapes.len(), 0);
    output.drop_without_applying_deltas();
}

#[test]
fn switching_the_bound_value_swaps_the_page_body() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        "one.xml",
        r#"<Page id="one" title="One"><Text>first page</Text></Page>"#,
    );
    write(
        dir.path(),
        "two.xml",
        r#"<Page id="two" title="Two"><Text>second page</Text></Page>"#,
    );
    let state = State::new().with("page", "one");
    let mut runtime = XmlRuntime::new(shell(), state, Theme::dark());
    runtime.scan_pages(dir.path()).unwrap();
    let before = run(&mut runtime);
    let before_shapes = before.shapes.len();
    before.drop_without_applying_deltas();

    runtime.state_mut().set("page", "two");
    let after = run(&mut runtime);
    assert_ne!(after.shapes.len(), 0);
    assert!(
        runtime.stats().rendered_nodes >= 4,
        "both pages render through the same runtime"
    );
    after.drop_without_applying_deltas();
    assert!(before_shapes > 0);
}

#[test]
fn a_dropped_file_joins_the_strip_after_a_rescan() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        "one.xml",
        r#"<Page id="one" title="One"><Text>1</Text></Page>"#,
    );
    let mut runtime = XmlRuntime::new(shell(), State::new(), Theme::dark());
    assert_eq!(runtime.scan_pages(dir.path()).unwrap(), 1);
    write(
        dir.path(),
        "two.xml",
        r#"<Page id="two" title="Two"><Text>2</Text></Page>"#,
    );
    assert_eq!(runtime.scan_pages(dir.path()).unwrap(), 2);
    assert!(runtime.reload_page("two"));
}

#[test]
fn a_broken_page_does_not_take_the_shell_down() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        "good.xml",
        r#"<Page id="good" title="Good"><Text>ok</Text></Page>"#,
    );
    write(dir.path(), "bad.xml", r#"<Page id="bad"><Bogus /></Page>"#);
    let mut runtime = XmlRuntime::new(shell(), State::new().with("page", "bad"), Theme::dark());
    runtime.scan_pages(dir.path()).unwrap();
    let output = run(&mut runtime);
    assert_ne!(output.shapes.len(), 0, "the strip still draws");
    output.drop_without_applying_deltas();
}

#[test]
fn registry_reloads_only_changed_files() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("live.xml");
    write(
        dir.path(),
        "live.xml",
        r#"<Page id="live" title="Live"><Text>v1</Text></Page>"#,
    );
    let mut registry = PageRegistry::new();
    registry.add(&XmlPage::file(&path));
    assert!(matches!(registry.view("live"), PageView::Ready(_)));
    assert!(registry.refresh_changed().is_empty(), "nothing changed yet");

    std::thread::sleep(std::time::Duration::from_millis(1100));
    write(
        dir.path(),
        "live.xml",
        r#"<Page id="live" title="Live"><Text>v2</Text></Page>"#,
    );
    assert_eq!(registry.refresh_changed(), vec!["live".to_owned()]);
}

#[test]
fn inline_pages_need_no_filesystem() {
    let mut runtime = XmlRuntime::new(shell(), State::new(), Theme::dark());
    runtime.add_page(&XmlPage::inline(
        "inline",
        "Inline",
        r#"<Page id="inline" title="Inline"><Text>built in</Text></Page>"#,
    ));
    let output = run(&mut runtime);
    assert_ne!(output.shapes.len(), 0);
    output.drop_without_applying_deltas();
}
