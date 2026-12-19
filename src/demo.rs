use crate::{AppBuilder, Event, Result, State};

/// Runs the full demonstration bundled with the crate.
pub fn run() -> Result<()> {
    let state = State::new()
        .with("count", 12)
        .with("progress", 68.0)
        .with("volume", 72.0)
        .with("name", "Rust + wgpu")
        .with("enabled", true)
        .with("status", "All systems operational")
        .with("latency", "8.4 ms");
    AppBuilder::from_xml(include_str!("../examples/dashboard.xml"))?
        .with_initial_state(state)
        .on_event(handle_event)
        .launch()
}

fn handle_event(state: &mut State, event: Event) {
    let action = event.action;
    match action.as_str() {
        "increment" => {
            let count = state.number_or("count", 0.0) + 1.0;
            state.set("count", count);
            state.set("progress", (count * 7.0) % 100.0);
            state.set("status", "Frame committed to wgpu");
        }
        "decrement" => {
            let count = (state.number_or("count", 0.0) - 1.0).max(0.0);
            state.set("count", count);
            state.set("progress", (count * 7.0) % 100.0);
            state.set("status", "State updated without rebuilding the window");
        }
        "reset" => {
            state.set("count", 0);
            state.set("progress", 0.0);
            state.set("status", "Counter reset");
        }
        "simulate" => {
            let next = (state.number_or("progress", 0.0) + 13.0) % 100.0;
            state.set("progress", next);
            state.set("latency", format!("{:.1} ms", 4.0 + next / 10.0));
            state.set("status", "Simulated GPU workload complete");
        }
        "name_changed" => state.set("status", "Text binding synchronized"),
        "volume_changed" => state.set("status", "Slider binding synchronized"),
        "enabled_changed" => {
            let enabled = state.boolean_or("enabled", false);
            state.set(
                "status",
                if enabled {
                    "Renderer enabled"
                } else {
                    "Renderer paused"
                },
            );
        }
        _ => state.set("status", format!("Unhandled action: {action}")),
    }
}
