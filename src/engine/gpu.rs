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
#[cfg(windows)]
#[derive(Debug)]
struct WindowsDisplay;

#[cfg(windows)]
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

/// X11 display handle provider: wgpu needs the `Display*` at instance
/// creation so its Vulkan/GL backends can match the surface's visual.
#[cfg(unix)]
#[derive(Debug)]
struct UnixDisplay {
    display: *mut std::ffi::c_void,
    screen: i32,
}

// SAFETY: the Xlib `Display*` is only read by wgpu during instance creation on
// the same thread that owns the window; the handle itself is plain data.
#[cfg(unix)]
unsafe impl Send for UnixDisplay {}
#[cfg(unix)]
unsafe impl Sync for UnixDisplay {}

#[cfg(unix)]
impl raw_window_handle::HasDisplayHandle for UnixDisplay {
    fn display_handle(
        &self,
    ) -> Result<raw_window_handle::DisplayHandle<'_>, raw_window_handle::HandleError> {
        let raw = raw_window_handle::RawDisplayHandle::Xlib(raw_window_handle::XlibDisplayHandle::new(
            std::ptr::NonNull::new(self.display),
            self.screen,
        ));
        // SAFETY: the display pointer outlives the borrowed handle because the
        // window (and its X connection) owns it for the whole process.
        Ok(unsafe { raw_window_handle::DisplayHandle::borrow_raw(raw) })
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
            // Linux: Vulkan when a driver is available, then OpenGL (Mesa
            // llvmpipe / Zink) which also works on Xvfb without a GPU.
            vec![wgpu::Backends::PRIMARY, wgpu::Backends::GL]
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
        #[cfg(windows)]
        let (instance, raw) = {
            let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle()
                .with_display_handle(Box::new(WindowsDisplay));
            descriptor.backends = backends;
            let instance = wgpu::Instance::new(descriptor);
            let mut win32 = raw_window_handle::Win32WindowHandle::new(
                std::num::NonZeroIsize::new(hwnd).ok_or("null hwnd")?,
            );
            win32.hinstance = std::num::NonZeroIsize::new(hinstance);
            let raw = raw_window_handle::RawWindowHandle::Win32(win32);
            (instance, raw)
        };
        // On X11 `hwnd` carries the XID and `hinstance` the `Display*`.
        #[cfg(unix)]
        let (instance, raw) = {
            let display = hinstance as *mut std::ffi::c_void;
            if display.is_null() || hwnd == 0 {
                return Err("null X11 display or window".to_owned());
            }
            // SAFETY: `XDefaultScreen` only reads the connection pointer.
            let screen = unsafe { x11::XDefaultScreen(display) };
            let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle()
                .with_display_handle(Box::new(UnixDisplay { display, screen }));
            descriptor.backends = backends;
            let instance = wgpu::Instance::new(descriptor);
            let raw = raw_window_handle::RawWindowHandle::Xlib(raw_window_handle::XlibWindowHandle::new(
                hwnd as std::os::raw::c_ulong,
            ));
            (instance, raw)
        };
        let display_handle = {
            #[cfg(windows)]
            {
                raw_window_handle::RawDisplayHandle::Windows(raw_window_handle::WindowsDisplayHandle::new())
            }
            #[cfg(unix)]
            {
                raw_window_handle::RawDisplayHandle::Xlib(raw_window_handle::XlibDisplayHandle::new(
                    std::ptr::NonNull::new(hinstance as *mut std::ffi::c_void),
                    // SAFETY: display pointer validated above.
                    unsafe { x11::XDefaultScreen(hinstance as *mut std::ffi::c_void) },
                ))
            }
        };
        // SAFETY: the window and its display connection outlive the surface
        // because `Gpu` is owned by the app loop together with `Window`.
        let surface = unsafe {
            instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle {
                raw_window_handle: raw,
                raw_display_handle: Some(display_handle),
            })
        }
        .map_err(|error| format!("create_surface: {error}"))?;
        // Try the dedicated adapter first, then a low-power one, and finally
        // accept a software fallback (llvmpipe / WARP) instead of failing to
        // start when no hardware GPU is exposed.
        let attempts = [
            (wgpu::PowerPreference::HighPerformance, false),
            (wgpu::PowerPreference::LowPower, false),
            (wgpu::PowerPreference::LowPower, true),
        ];
        let mut last_error = String::new();
        let mut adapter = None;
        for (power_preference, force_fallback_adapter) in attempts {
            match block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference,
                compatible_surface: Some(&surface),
                force_fallback_adapter,
                apply_limit_buckets: false,
            })) {
                Ok(found) => {
                    adapter = Some(found);
                    break;
                }
                Err(error) => last_error = format!("request_adapter: {error}"),
            }
        }
        let adapter = adapter.ok_or(last_error)?;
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

#[cfg(unix)]
mod x11 {
    use std::ffi::c_void;
    #[link(name = "X11")]
    unsafe extern "C" {
        pub fn XDefaultScreen(display: *mut c_void) -> i32;
    }
}
