//! Access to the shared native wgpu render state.

use bettterrsui::AppBuilder;

fn main() -> bettterrsui::Result<()> {
    AppBuilder::from_xml(
        r#"<Ui title="Custom wgpu resources" size="640x420">
            <Card><Column>
                <Text font_size="24" strong="true">Shared wgpu device</Text>
                <Text color="muted">Check stdout for the selected native backend.</Text>
                <Text>Use on_setup to register custom egui_wgpu callbacks.</Text>
            </Column></Card>
        </Ui>"#,
    )?
    .on_setup(|context| {
        let render_state = context
            .wgpu_render_state
            .as_ref()
            .expect("bettterrsui always launches with wgpu");
        println!("wgpu adapter: {:?}", render_state.adapter.get_info());
        println!("device and queue are available for custom render passes");
    })
    .launch()
}
