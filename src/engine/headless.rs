//! Headless engine verification for WS12: a minimal XAML window + card + button
//! is parsed and laid out through the real `layout::render` path on an
//! off-screen wgpu device (no visible window), then a synthetic pointer press
//! exercises the button hit-test and action dispatch.

#![allow(unsafe_code)]

use crate::engine::gpu::block_on;
use crate::engine::layout::{self, UiState};
use crate::engine::painter::Painter;
use crate::Document;

/// Minimal XAML acceptance sample: window + card + button.
const MINIMAL_XAML: &str = r#"
<Window xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"
        xmlns:x="http://schemas.microsoft.com/winfx/2006/xaml"
        Title="Demo" Width="800" Height="600">
  <StackPanel Orientation="Vertical">
    <Border Padding="12" CornerRadius="16">
      <TextBlock x:Name="caption" Text="Card title" />
      <Button x:Name="ok" Content="OK" Click="increment:clicks" />
    </Border>
  </StackPanel>
</Window>
"#;

fn headless_device() -> Option<(wgpu::Device, wgpu::Queue)> {
    let descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
    let instance = wgpu::Instance::new(descriptor);
    let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: None,
        force_fallback_adapter: false,
        apply_limit_buckets: false,
    }))
    .ok()?;
    let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("ws12-headless"),
        required_features: wgpu::Features::empty(),
        required_limits: wgpu::Limits::default(),
        experimental_features: wgpu::ExperimentalFeatures::disabled(),
        memory_hints: wgpu::MemoryHints::default(),
        trace: wgpu::Trace::Off,
    }))
    .ok()?;
    Some((device, queue))
}

#[test]
fn minimal_xaml_renders_and_button_is_clickable() {
    let document = Document::parse_xaml(MINIMAL_XAML).expect("minimal XAML must parse");
    assert_eq!(document.root.kind, crate::NodeKind::Window);
    assert_eq!(document.root.attr("title"), Some("Demo"));
    assert_eq!(document.root.attr("size"), Some("800x600"));

    let Some((device, queue)) = headless_device() else {
        eprintln!("ws12: no headless GPU device available; skipped render assertions");
        return;
    };
    let mut painter = Painter::new(&device, wgpu::TextureFormat::Bgra8UnormSrgb);
    let mut state = UiState::default();

    // First frame: the card, caption and button must produce instances.
    painter.begin(&queue, 800.0, 600.0);
    layout::render(&mut painter, &mut state, &document.root, 18.0, 16.0, 764.0);
    let (rects, texts) = painter.last_counts();
    eprintln!("ws12: first frame rects={rects} texts={texts}");
    assert!(rects > 0, "card/button rects must be recorded");
    assert!(texts > 0, "caption/button text must be recorded");

    // Synthetic press inside the button: layout puts the card at x=18,y=16,
    // padding 12, caption line ~21px tall, so the button sits around
    // x=30..118, y=57..91. The pointer lands well inside that box.
    state.mouse = (60.0, 70.0);
    state.pressed = true;
    painter.begin(&queue, 800.0, 600.0);
    layout::render(&mut painter, &mut state, &document.root, 18.0, 16.0, 764.0);
    assert_eq!(state.clicks, 1, "button click must dispatch increment:clicks");
    assert!(!state.pressed, "pressed flag is consumed by the hit widget");
}
