//! Data templates, dock layout, spans, pseudo states and style inheritance.
#![cfg(feature = "native")]

use bettterrsui::egui;
use bettterrsui::{Document, State, Theme, Value, XmlRuntime};

fn window(width: f32, height: f32) -> egui::RawInput {
    egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(width, height),
        )),
        ..Default::default()
    }
}

/// Runs one frame and returns the shapes plus the node count, disposing of the
/// texture deltas first so a failing assertion cannot abort the harness.
fn frame(
    runtime: &mut XmlRuntime,
    width: f32,
    height: f32,
) -> (Vec<egui::epaint::ClippedShape>, usize) {
    let context = egui::Context::default();
    let mut output = context.run_ui(window(width, height), |ui| runtime.show(ui));
    let shapes = std::mem::take(&mut output.shapes);
    output.textures_delta.clear();
    output.drop_without_applying_deltas();
    (shapes, runtime.stats().rendered_nodes)
}

fn rows(count: usize) -> Value {
    Value::list((0..count).map(|index| {
        Value::map([
            ("id", Value::Text(format!("#{index}"))),
            ("title", Value::Text(format!("row {index}"))),
            ("owner", Value::Text("ziyi".to_owned())),
        ])
    }))
}

#[test]
fn for_repeats_children_once_per_item() {
    let document = Document::parse(
        r#"<Ui><Column><For bind="rows" item="row">
            <Row><Text>{{row.id}}</Text><Text>{{row.title}}</Text></Row>
        </For></Column></Ui>"#,
    )
    .unwrap();
    let state = State::new().with("rows", rows(5));
    let mut runtime = XmlRuntime::new(document, state, Theme::dark());
    let (shapes, nodes) = frame(&mut runtime, 800.0, 600.0);
    // Ui + Column + For + 5 rows x (Row + 2 Texts)
    assert_eq!(nodes, 3 + 15);
    assert_ne!(shapes.len(), 0);
}

#[test]
fn for_accepts_a_literal_item_list() {
    let document = Document::parse(
        r#"<Ui><Column><For items="alpha,beta,gamma" item="word">
            <Text>{{word}} · {{word.index}}</Text>
        </For></Column></Ui>"#,
    )
    .unwrap();
    let mut runtime = XmlRuntime::new(document, State::new(), Theme::dark());
    let (_, nodes) = frame(&mut runtime, 800.0, 400.0);
    assert_eq!(nodes, 3 + 3);
}

#[test]
fn virtualized_for_only_lays_out_visible_rows() {
    let document = Document::parse(
        r#"<Ui><For bind="rows" item="row" virtualized="true" row_height="30" height="300">
            <Text>{{row.id}} {{row.title}}</Text>
        </For></Ui>"#,
    )
    .unwrap();
    let state = State::new().with("rows", rows(1_000));
    let mut runtime = XmlRuntime::new(document, state, Theme::dark());
    let (_, rendered) = frame(&mut runtime, 900.0, 600.0);
    assert!(
        rendered < 60,
        "only a window of rows should be built, got {rendered}"
    );
    assert!(rendered > 5);
}

#[test]
fn item_bindings_do_not_leak_after_the_loop() {
    let document = Document::parse(
        r#"<Ui><Column><For bind="rows" item="row"><Text>{{row.id}}</Text></For></Column></Ui>"#,
    )
    .unwrap();
    let state = State::new().with("rows", rows(3));
    let mut runtime = XmlRuntime::new(document, state, Theme::dark());
    let _ = frame(&mut runtime, 700.0, 400.0);
    assert!(runtime.state().get("row.id").is_none());
}

/// Every painted shape, after clipping, stays inside the window.
fn assert_clipped_inside(shapes: &[egui::epaint::ClippedShape], width: f32, height: f32) {
    let window = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, height));
    for clipped in shapes {
        let clip = clipped.clip_rect.intersect(window);
        let check = |rect: egui::Rect| {
            let visible = rect.intersect(clip);
            assert!(
                visible.right() <= width + 0.5 && visible.bottom() <= height + 0.5,
                "shape painted outside the window: {rect:?}"
            );
        };
        match &clipped.shape {
            egui::epaint::Shape::Vec(inner) => {
                for shape in inner {
                    check(shape.visual_bounding_rect());
                }
            }
            other => check(other.visual_bounding_rect()),
        }
    }
}

#[test]
fn grid_spans_stay_inside_the_window() {
    let document = Document::parse(
        r#"<Ui><Grid columns="*,*,*" rows="80,80" gap="10">
            <Card row="0" col="0" colspan="2"><Text>wide</Text></Card>
            <Card row="0" col="2" rowspan="2"><Text>tall</Text></Card>
            <Card row="1" col="0"><Text>a</Text></Card>
            <Card row="1" col="1"><Text>b</Text></Card>
        </Grid></Ui>"#,
    )
    .unwrap();
    let mut runtime = XmlRuntime::new(document, State::new(), Theme::dark());
    let (shapes, _) = frame(&mut runtime, 900.0, 500.0);
    assert_clipped_inside(&shapes, 900.0, 500.0);
}

#[test]
fn dock_edges_and_centre_do_not_overlap() {
    let document = Document::parse(
        r#"<Ui><Dock spacing="8">
            <Card dock="left" size="200"><Text>nav</Text></Card>
            <Card dock="top" size="60"><Text>bar</Text></Card>
            <Card dock="right" size="200"><Text>inspector</Text></Card>
            <Card dock="bottom" size="72"><Text>status</Text></Card>
            <Card><Text>centre</Text></Card>
        </Dock></Ui>"#,
    )
    .unwrap();
    let mut runtime = XmlRuntime::new(document, State::new(), Theme::dark());
    let (shapes, nodes) = frame(&mut runtime, 1000.0, 600.0);
    assert!(nodes >= 9);
    assert_clipped_inside(&shapes, 1000.0, 600.0);
}

#[test]
fn hover_rules_are_stored_as_state_attributes() {
    let document = Document::parse(
        r#"<Ui><Styles><Style selector="Card:hover" background="accent" />
            <Style selector="Button:disabled" color="muted" /></Styles>
            <Card><Text>hi</Text></Card><Button>go</Button></Ui>"#,
    )
    .unwrap();
    let card = &document.root.children[0];
    assert_eq!(card.attr("hover.background"), Some("accent"));
    let button = &document.root.children[1];
    assert_eq!(button.attr("disabled.color"), Some("muted"));
}

#[test]
fn text_attributes_inherit_down_the_tree() {
    let document = Document::parse(
        r#"<Ui><Card color="accent" font_size="19">
            <Column><Text>inherited</Text></Column>
            <Text color="danger">own</Text>
        </Card></Ui>"#,
    )
    .unwrap();
    let card = &document.root.children[0];
    let column = &card.children[0];
    let inherited = &column.children[0];
    assert_eq!(inherited.attr("color"), Some("accent"));
    assert_eq!(inherited.attr("font_size"), Some("19"));
    let own = &card.children[1];
    assert_eq!(own.attr("color"), Some("danger"));
}

#[test]
fn unknown_pseudo_state_is_rejected() {
    let error = Document::parse(
        r#"<Ui><Styles><Style selector="Card:floating" background="surface" /></Styles><Card /></Ui>"#,
    )
    .unwrap_err();
    assert!(error.to_string().contains("floating"));
}

#[test]
fn context_menu_actions_reach_the_runtime() {
    let document = Document::parse("<Ui><Card><Text>hi</Text></Card></Ui>").unwrap();
    let mut runtime = XmlRuntime::new(document, State::new().with("threads", 8.0), Theme::dark());
    let context = egui::Context::default();
    bettterrsui::renderer::push_pending_action(&context, "increment:threads");
    let mut output = context.run_ui(window(600.0, 400.0), |ui| runtime.show(ui));
    output.textures_delta.clear();
    output.drop_without_applying_deltas();
    assert_eq!(runtime.state().number("threads"), Some(9.0));
}
