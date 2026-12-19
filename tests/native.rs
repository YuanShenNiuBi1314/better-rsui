//! Headless rendering and hot-reload integration tests.
#![cfg(feature = "native")]

use better_rsui::{Document, State, Theme, XmlRuntime};

#[test]
fn renders_without_a_window() {
    let document = Document::parse(
        r#"<Ui><Column>
            <Text>Hello {{name}}</Text>
            <Button on_click="save">Save</Button>
            <Slider bind="volume" min="0" max="100" />
            <Progress value="{{progress}}" max="100" />
        </Column></Ui>"#,
    )
    .unwrap();
    let state = State::new()
        .with("name", "wgpu")
        .with("volume", 50.0)
        .with("progress", 75.0);
    let mut runtime = XmlRuntime::new(document, state, Theme::dark());
    let context = better_rsui::egui::Context::default();
    let output = context.run_ui(better_rsui::egui::RawInput::default(), |ui| {
        runtime.show(ui);
    });
    assert_ne!(output.shapes.len(), 0);
    assert_eq!(runtime.stats().rendered_nodes, 6);
    output.drop_without_applying_deltas();
}

#[test]
fn rows_use_content_height_instead_of_remaining_height() {
    let document = Document::parse(
        r"<Ui><Column>
            <Text>First</Text><Text>Second</Text>
            <Row><Button>One</Button><Button>Two</Button></Row>
            <Card><Column><Text>Card first</Text><Text>Card second</Text></Column></Card>
            <Text>Last</Text>
        </Column></Ui>",
    )
    .unwrap();
    let mut runtime = XmlRuntime::new(document, State::new(), Theme::dark());
    let context = better_rsui::egui::Context::default();
    let mut used_height = 0.0;
    let output = context.run_ui(
        better_rsui::egui::RawInput {
            screen_rect: Some(better_rsui::egui::Rect::from_min_size(
                better_rsui::egui::Pos2::ZERO,
                better_rsui::egui::vec2(600.0, 500.0),
            )),
            ..Default::default()
        },
        |ui| {
            runtime.show(ui);
            used_height = ui.min_rect().height();
        },
    );
    assert!(
        used_height > 40.0 && used_height < 250.0,
        "content should stay compact, got height {used_height}"
    );
    output.drop_without_applying_deltas();
}

#[test]
fn card_width_includes_padding_and_border() {
    let document = Document::parse(
        r#"<Ui><Row><Card width="210" padding="18"><Text>Fit</Text></Card></Row></Ui>"#,
    )
    .unwrap();
    let mut runtime = XmlRuntime::new(document, State::new(), Theme::dark());
    let context = better_rsui::egui::Context::default();
    let mut used_width = 0.0;
    let output = context.run_ui(
        better_rsui::egui::RawInput {
            screen_rect: Some(better_rsui::egui::Rect::from_min_size(
                better_rsui::egui::Pos2::ZERO,
                better_rsui::egui::vec2(600.0, 500.0),
            )),
            ..Default::default()
        },
        |ui| {
            runtime.show(ui);
            used_width = ui.min_rect().width();
        },
    );
    assert!(
        (209.0..=211.0).contains(&used_width),
        "card width should include its frame, got width {used_width}"
    );
    output.drop_without_applying_deltas();
}

#[test]
fn wrapped_rows_reflow_without_overflow() {
    let document = Document::parse(
        r#"<Ui><Column><Row wrap="true" spacing="10">
            <Card width="200"><Text>A</Text></Card>
            <Card width="200"><Text>B</Text></Card>
            <Card width="200"><Text>C</Text></Card>
            <Card width="200"><Text>D</Text></Card>
            <Card width="200"><Text>E</Text></Card>
            <Card width="200"><Text>F</Text></Card>
        </Row></Column></Ui>"#,
    )
    .unwrap();

    let measure = |width: f32| {
        let mut runtime = XmlRuntime::new(document.clone(), State::new(), Theme::dark());
        let context = better_rsui::egui::Context::default();
        let mut size = better_rsui::egui::Vec2::ZERO;
        let output = context.run_ui(
            better_rsui::egui::RawInput {
                screen_rect: Some(better_rsui::egui::Rect::from_min_size(
                    better_rsui::egui::Pos2::ZERO,
                    better_rsui::egui::vec2(width, 900.0),
                )),
                ..Default::default()
            },
            |ui| {
                runtime.show(ui);
                size = ui.min_rect().size();
            },
        );
        output.drop_without_applying_deltas();
        size
    };

    let wide = measure(1260.0);
    let narrow = measure(640.0);
    assert!(
        narrow.y > wide.y + 50.0,
        "narrow layout should stack more lines: wide {wide:?}, narrow {narrow:?}"
    );
    assert!(
        narrow.x <= 641.0,
        "wrapped rows must stay inside the window, got {narrow:?}"
    );
}

#[test]
fn hot_reload_preserves_state_and_rejects_bad_xml() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("view.xml");
    std::fs::write(&path, "<Ui title=\"one\"><Text>Hello</Text></Ui>").unwrap();
    let document = Document::load(&path).unwrap();
    let state = State::new().with("count", 42);
    let mut runtime = XmlRuntime::new(document, state, Theme::dark());
    runtime.watch_file(&path);

    std::fs::write(
        &path,
        "<Ui title=\"version two\"><Text>Hello world</Text><Button>Go</Button></Ui>",
    )
    .unwrap();
    assert!(runtime.reload_now().unwrap());
    assert_eq!(runtime.document().root.attr("title"), Some("version two"));
    assert_eq!(runtime.state().number("count"), Some(42.0));

    std::fs::write(&path, "<Ui><Unknown /></Ui>").unwrap();
    assert!(runtime.reload_now().is_err());
    assert_eq!(runtime.document().root.attr("title"), Some("version two"));
    assert!(runtime.reload_error().is_some());
}

#[test]
fn grid_tracks_never_let_columns_overlap() {
    // 250 + 300 + gaps leaves 380 for the star column, which is narrower than
    // the 3 x 180 cards it holds. The cell must clip instead of painting over
    // the right rail.
    let document = Document::parse(
        r#"<Ui>
            <Grid columns="250,*,300" gap="16">
                <Card><Text>rail</Text></Card>
                <Row spacing="14">
                    <Card width="180"><Text>a</Text></Card>
                    <Card width="180"><Text>b</Text></Card>
                    <Card width="180"><Text>c</Text></Card>
                </Row>
                <Card><Text>activity</Text></Card>
            </Grid>
        </Ui>"#,
    )
    .unwrap();
    let mut runtime = XmlRuntime::new(document, State::new(), Theme::dark());
    let context = better_rsui::egui::Context::default();
    let mut output = context.run_ui(
        better_rsui::egui::RawInput {
            screen_rect: Some(better_rsui::egui::Rect::from_min_size(
                better_rsui::egui::Pos2::ZERO,
                better_rsui::egui::vec2(946.0, 600.0),
            )),
            ..Default::default()
        },
        |ui| {
            runtime.show(ui);
        },
    );
    // Every painted shape stays inside the window; the star cell clips.
    // Deltas are cleared first so a failing assertion cannot abort the test
    // harness from a destructor.
    let shapes = std::mem::take(&mut output.shapes);
    output.textures_delta.clear();
    output.drop_without_applying_deltas();
    for clipped in &shapes {
        if let better_rsui::egui::epaint::Shape::Vec(shapes) = &clipped.shape {
            for shape in shapes {
                let rect = shape.visual_bounding_rect();
                assert!(rect.right() <= 946.5, "shape escaped the window: {rect:?}");
            }
        }
    }
}

#[test]
fn stylesheet_rules_reach_the_runtime() {
    let document = Document::parse(
        r#"<Ui>
            <Styles>
                <Style selector="Button.primary" height="52" rounding="26" />
                <Style target="Text" class="muted" color="muted" />
            </Styles>
            <Button class="primary" on_click="go">Go</Button>
            <Text class="muted">caption</Text>
        </Ui>"#,
    )
    .unwrap();
    assert_eq!(document.styles.len(), 2);
    assert_eq!(document.root.children[0].attr("height"), Some("52"));
    assert_eq!(document.root.children[1].attr("color"), Some("muted"));
    let mut runtime = XmlRuntime::new(document, State::new(), Theme::dark());
    let context = better_rsui::egui::Context::default();
    let output = context.run_ui(better_rsui::egui::RawInput::default(), |ui| {
        runtime.show(ui);
    });
    assert_ne!(output.shapes.len(), 0);
    output.drop_without_applying_deltas();
}

#[test]
fn xaml_files_load_through_the_same_entry_point() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("page.xaml");
    std::fs::write(
        &path,
        r#"<Window xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"
                   Title="From XAML" Width="800" Height="600">
              <StackPanel Orientation="Vertical">
                <TextBlock Text="Hello" FontSize="20" />
                <Button Content="Go" Click="go" />
                <TextBox Text="{Binding Name}" />
              </StackPanel>
            </Window>"#,
    )
    .unwrap();
    let document = Document::load(&path).unwrap();
    assert_eq!(document.root.attr("title"), Some("From XAML"));
    assert_eq!(document.root.attr("size"), Some("800x600"));
    let column = &document.root.children[0];
    assert_eq!(column.children[1].attr("variant"), Some("secondary"));
    assert_eq!(column.children[2].attr("bind"), Some("name"));
    assert_eq!(document.base_dir.as_deref(), Some(directory.path()));
    let mut runtime = XmlRuntime::new(document, State::new(), Theme::dark());
    assert_eq!(runtime.state().text("name").as_deref(), Some(""));
    let context = better_rsui::egui::Context::default();
    let output = context.run_ui(better_rsui::egui::RawInput::default(), |ui| {
        runtime.show(ui);
    });
    assert_ne!(output.shapes.len(), 0);
    output.drop_without_applying_deltas();
}

#[test]
fn plugins_fill_seats_and_survive_unmounting() {
    use better_rsui::Event;
    use better_rsui::plugin::{Plugin, RenderFn, WidgetContext};

    struct Seats;

    fn badge(context: &mut WidgetContext<'_>) -> Option<Event> {
        context.ui.label("from-plugin");
        None
    }

    impl Plugin for Seats {
        fn name(&self) -> &'static str {
            "seats"
        }

        fn slots(&self) -> Vec<(&'static str, RenderFn)> {
            vec![("kpi", badge as RenderFn), ("rail", badge as RenderFn)]
        }

        fn widgets(&self) -> Vec<(&'static str, RenderFn)> {
            vec![("gauge", badge as RenderFn)]
        }
    }

    let document = Document::parse(
        r#"<Ui>
            <Slot name="kpi" fallback="true"><Text>fallback</Text></Slot>
            <Slot name="rail" />
            <Custom widget="gauge" />
        </Ui>"#,
    )
    .unwrap();
    let mut runtime = XmlRuntime::new(document, State::new(), Theme::dark());
    runtime.register_plugin(Seats);

    let context = better_rsui::egui::Context::default();
    let output = context.run_ui(better_rsui::egui::RawInput::default(), |ui| {
        runtime.show(ui);
    });
    assert_ne!(output.shapes.len(), 0);
    output.drop_without_applying_deltas();

    assert_eq!(runtime.registry().read().unwrap().slot("kpi").len(), 1);
    assert_eq!(runtime.registry().read().unwrap().slot("rail").len(), 1);
    assert!(runtime.registry().read().unwrap().widget("gauge").is_some());

    assert!(runtime.hide_plugin("seats"));
    assert!(runtime.registry().read().unwrap().is_empty());
    let output = context.run_ui(better_rsui::egui::RawInput::default(), |ui| {
        runtime.show(ui);
    });
    assert!(!output.shapes.is_empty(), "fallback text should render");
    output.drop_without_applying_deltas();
}

#[test]
fn plugin_actions_mount_and_unmount_by_name() {
    use better_rsui::Event;
    use better_rsui::plugin::{Plugin, RenderFn, WidgetContext};

    struct Seats;

    fn badge(context: &mut WidgetContext<'_>) -> Option<Event> {
        context.ui.label("plugin");
        None
    }

    impl Plugin for Seats {
        fn name(&self) -> &'static str {
            "seats"
        }

        fn slots(&self) -> Vec<(&'static str, RenderFn)> {
            vec![("kpi", badge as RenderFn)]
        }
    }

    let document = Document::parse(
        r#"<Ui><Slot name="kpi" fallback="true"><Text>empty</Text></Slot>
            <Button on_click="plugin:remove=seats">off</Button>
            <Button on_click="plugin:add=seats">on</Button></Ui>"#,
    )
    .unwrap();
    let mut runtime = XmlRuntime::new(document, State::new(), Theme::dark());
    runtime.register_plugin(Seats);
    assert_eq!(runtime.registry().read().unwrap().slot("kpi").len(), 1);

    assert!(runtime.apply_plugin_action("plugin:remove=seats"));
    assert!(runtime.registry().read().unwrap().is_empty());
    assert!(runtime.apply_plugin_action("plugin:add=seats"));
    assert_eq!(runtime.registry().read().unwrap().slot("kpi").len(), 1);
}

#[test]
fn system_actions_parse_without_opening_a_window() {
    let request = better_rsui::system::parse("pick:file=path=*.png").unwrap();
    assert!(matches!(
        request,
        better_rsui::Request::PickFile { ref key, ref filter }
            if key == "path" && filter.as_deref() == Some("*.png")
    ));
    assert!(matches!(
        better_rsui::system::parse("notify=Build|done"),
        Some(better_rsui::Request::Notify { .. })
    ));
    assert!(better_rsui::system::parse("increment:clicks").is_none());
}
