//! wgpu instance / surface / device setup driven by our own window handle.
#![allow(unsafe_code)]

use std::future::Future;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

/// Tiny executor: wgpu's native futures resolve without an async runtime.
pub fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    let waker = Waker::noop();
    let mut context = Context::from_waker(waker);
    loop {
        if let Poll::Ready(value) = future.as_mut().poll(&mut context) {
            return value;
        }
        std::thread::yield_now();
    }
}

/// Windows display handle provider for wgpu's instance descriptor.
#[derive(Debug)]
struct WindowsDisplay;

impl raw_window_handle::HasDisplayHandle for WindowsDisplay {
    fn display_handle(
        &self,
    ) -> Result<raw_window_handle::DisplayHandle<'_>, raw_window_handle::HandleError> {
        // SAFETY: WindowsDisplayHandle is a zero-sized marker valid for the process lifetime.
        Ok(unsafe {
            raw_window_handle::DisplayHandle::borrow_raw(raw_window_handle::RawDisplayHandle::Windows(
                raw_window_handle::WindowsDisplayHandle::new(),
            ))
        })
    }
}

/// GPU state bound to one window surface.
pub struct Gpu {
    pub surface: wgpu::Surface<'static>,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub config: wgpu::SurfaceConfiguration,
}

impl Gpu {
    /// Creates the surface for `hwnd` and requests a high-performance adapter.
    ///
    /// On Windows DX12 is tried first: measured on this machine (Quadro P2000,
    /// 1700x900, showcase home page) DX12 cuts `queue.submit` from ~0.70 ms to
    /// ~0.52 ms and whole-process CPU per frame from ~8.0 ms to ~5.1 ms compared
    /// with the Vulkan backend, with the same adapter. If DX12 cannot provide a
    /// device we fall back to wgpu's primary backend set.
    /// `RSUI_ENGINE_BACKEND=vulkan|dx12|gl` pins a backend for benchmarking.
    pub fn new(hwnd: isize, hinstance: isize, width: u32, height: u32) -> Result<Self, String> {
        let candidates: Vec<wgpu::Backends> = if let Ok(spec) = std::env::var("RSUI_ENGINE_BACKEND") {
            vec![match spec.trim().to_ascii_lowercase().as_str() {
                "vulkan" | "vk" => wgpu::Backends::VULKAN,
                "dx12" => wgpu::Backends::DX12,
                "gl" | "opengl" => wgpu::Backends::GL,
                _ => wgpu::Backends::PRIMARY,
            }]
        } else if cfg!(windows) {
            vec![wgpu::Backends::DX12, wgpu::Backends::PRIMARY]
        } else {
            vec![wgpu::Backends::PRIMARY]
        };
        let mut last_error = String::from("no backend available");
        for backends in candidates {
            match Self::try_new(hwnd, hinstance, width, height, backends) {
                Ok(gpu) => return Ok(gpu),
                Err(error) => last_error = error,
            }
        }
        Err(last_error)
    }

    fn try_new(hwnd: isize, hinstance: isize, width: u32, height: u32, backends: wgpu::Backends) -> Result<Self, String> {
        let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle().with_display_handle(Box::new(WindowsDisplay));
        descriptor.backends = backends;
        let instance = wgpu::Instance::new(descriptor);
        let mut win32 = raw_window_handle::Win32WindowHandle::new(
            std::num::NonZeroIsize::new(hwnd).ok_or("null hwnd")?,
        );
        win32.hinstance = std::num::NonZeroIsize::new(hinstance);
        let raw = raw_window_handle::RawWindowHandle::Win32(win32);
        // SAFETY: the HWND comes from our live `Window`, which outlives the surface.
        let surface = unsafe {
                        instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle {
                raw_window_handle: raw,
                raw_display_handle: Some(raw_window_handle::RawDisplayHandle::Windows(
                    raw_window_handle::WindowsDisplayHandle::new(),
                )),
            })
        }
        .map_err(|error| format!("create_surface: {error}"))?;
        let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: Some(&surface),
            force_fallback_adapter: false,
            apply_limit_buckets: false,
        }))
        .map_err(|error| format!("request_adapter: {error}"))?;
        let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("better-rsui-engine"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::default(),
            experimental_features: wgpu::ExperimentalFeatures::disabled(),
            memory_hints: wgpu::MemoryHints::default(),
            trace: wgpu::Trace::Off,
        }))
        .map_err(|error| format!("request_device: {error}"))?;
        let mut config = surface
            .get_default_config(&adapter, width.max(1), height.max(1))
            .ok_or("surface has no default configuration")?;
        config.present_mode = wgpu::PresentMode::AutoVsync;
        // WS06: a transparent swap chain is required so the DWM acrylic/mica
        // backdrop shows through. Opt-in via env var (offscreen default keeps
        // the baseline opaque surface).
        if std::env::var("RSUI_TRANSPARENT_SURFACE").is_ok() {
            config.alpha_mode = wgpu::CompositeAlphaMode::PreMultiplied;
        }
        surface.configure(&device, &config);
        Ok(Self {
            surface,
            adapter,
            device,
            queue,
            config,
        })
    }

    /// Reconfigures the swapchain after a client-area resize.
    pub fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        if self.config.width != width || self.config.height != height {
            self.config.width = width;
            self.config.height = height;
            self.surface.configure(&self.device, &self.config);
        }
    }

    /// Acquires the next frame image, reconfiguring once on loss/outdated.
    pub fn acquire(&mut self) -> Option<wgpu::SurfaceTexture> {
        match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame) | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => Some(frame),
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.surface.configure(&self.device, &self.config);
                match self.surface.get_current_texture() {
                    wgpu::CurrentSurfaceTexture::Success(frame)
                    | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => Some(frame),
                    _ => None,
                }
            }
            wgpu::CurrentSurfaceTexture::Timeout
            | wgpu::CurrentSurfaceTexture::Occluded
            | wgpu::CurrentSurfaceTexture::Validation => None,
        }
    }
}
