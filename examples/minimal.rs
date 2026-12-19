//! Minimal inline XML application.

use bettterrsui::AppBuilder;

fn main() -> bettterrsui::Result<()> {
    AppBuilder::from_xml(
        r#"<Ui title="Hello bettterrsui" size="520x320" padding="28">
            <Card>
                <Column spacing="16">
                    <Text font_size="26" strong="true">Hello, {{name}}!</Text>
                    <Text color="muted">This entire view was loaded from XML.</Text>
                    <TextInput bind="name" placeholder="Your name" />
                    <Button on_click="greet">Update greeting</Button>
                    <Text color="success">{{message}}</Text>
                </Column>
            </Card>
        </Ui>"#,
    )?
    .with_state("name", "Rust")
    .with_state("message", "Ready")
    .on_event(|state, event| {
        if event.action == "greet" {
            state.set("message", "State changed without recompiling the XML");
        }
    })
    .launch()
}
