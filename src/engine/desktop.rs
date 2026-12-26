//! Desktop wallpaper capture + CPU-side downsample / Gaussian blur for the
//! frosted backdrop behind the engine window.
//!
//! Design notes:
//!   * The Win32 capture path is fully guarded: a missing DC, a zero-size
//!     screen or any FFI failure returns [`None`] instead of panicking, so
//!     offscreen / CI builds never crash.
//!   * The downsample and blur filters are pure Rust functions with no FFI;
//!     they are unit tested offscreen and reused by the GPU upload path.
#![allow(unsafe_code)]

/// Captured RGBA backdrop buffer (top-left origin, 4 bytes per pixel).
#[derive(Clone, Debug, Default)]
pub struct CapturedBackdrop {
    pub width: u32,
    pub height: u32,
    /// RGBA, row-major, `width * height * 4` bytes.
    pub pixels: Vec<u8>,
}

/// Current desktop wallpaper file path (`SPI_GETDESKWALLPAPER`).
///
/// Returns `None` on non-Windows, on a non-interactive session or when the
/// system call fails.
#[cfg(windows)]
#[must_use]
pub fn wallpaper_path() -> Option<String> {
    const SPI_GETDESKWALLPAPER: u32 = 0x0073;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn SystemParametersInfoW(
            action: u32,
            param: u32,
            buffer: *mut u16,
            info: u32,
        ) -> i32;
    }

    // 260 chars is the classic MAX_PATH wallpaper buffer size.
    let mut buffer = [0u16; 260];
    // SAFETY: buffer is NUL-terminated UTF-16, sized to hold the result.
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETDESKWALLPAPER,
            buffer.len() as u32,
            buffer.as_mut_ptr(),
            0,
        )
    };
    if ok == 0 {
        return None;
    }
    let end = buffer.iter().position(|c| *c == 0).unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..end]).into()
}

/// Current desktop wallpaper file path. No portable API on this platform.
#[cfg(not(windows))]
#[must_use]
pub fn wallpaper_path() -> Option<String> {
    None
}

/// Captures the primary screen into a blurred RGBA buffer. On non-Windows
/// platforms there is no portable root-window capture, so this returns
/// `None`; the engine then skips the captured-wallpaper backdrop layer and
/// keeps painting its own background.
#[cfg(not(windows))]
#[must_use]
pub fn capture_blurred(_target_w: u32, _target_h: u32, _radius: f32) -> Option<CapturedBackdrop> {
    None
}

/// Captures the primary screen into a blurred, downsampled RGBA buffer.
///
/// `target_w` / `target_h` are the capture resolution (the engine uploads
/// this small buffer as a full-screen texture; the linear sampler stretches
/// it back to the window size). `radius` is the Gaussian blur radius in
/// pixels of the captured image.
///
/// Returns `None` on non-Windows or when the GDI capture fails.
#[cfg(windows)]
#[must_use]
pub fn capture_blurred(target_w: u32, target_h: u32, radius: f32) -> Option<CapturedBackdrop> {
    use std::ffi::c_void;

    const SM_CXSCREEN: i32 = 0;
    const SM_CYSCREEN: i32 = 1;
    const SRCCOPY: u32 = 0x00CC_0020;
    const DIB_RGB_COLORS: u32 = 0;
    const BI_RGB: u32 = 0;

    #[repr(C)]
    struct BitmapInfoHeader {
        size: u32,
        width: i32,
        height: i32,
        planes: u16,
        bit_count: u16,
        compression: u32,
        size_image: u32,
        x_pels: i32,
        y_pels: i32,
        clr_used: u32,
        clr_important: u32,
    }

    #[repr(C)]
    struct BitmapInfo {
        header: BitmapInfoHeader,
        colors: [u32; 1],
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetSystemMetrics(index: i32) -> i32;
        fn GetDC(hwnd: *mut c_void) -> *mut c_void;
        fn ReleaseDC(hwnd: *mut c_void, dc: *mut c_void) -> i32;
        fn CreateCompatibleDC(dc: *mut c_void) -> *mut c_void;
        fn DeleteDC(dc: *mut c_void) -> i32;
        fn CreateCompatibleBitmap(dc: *mut c_void, width: i32, height: i32) -> *mut c_void;
        fn SelectObject(dc: *mut c_void, object: *mut c_void) -> *mut c_void;
        fn DeleteObject(object: *mut c_void) -> i32;
        fn BitBlt(
            dst: *mut c_void,
            x: i32,
            y: i32,
            width: i32,
            height: i32,
            src: *mut c_void,
            sx: i32,
            sy: i32,
            rop: u32,
        ) -> i32;
        fn GetDIBits(
            dc: *mut c_void,
            bmp: *mut c_void,
            start: u32,
            lines: u32,
            bits: *mut c_void,
            info: *mut BitmapInfo,
            usage: u32,
        ) -> i32;
    }

    let screen_w = unsafe { GetSystemMetrics(SM_CXSCREEN) };
    let screen_h = unsafe { GetSystemMetrics(SM_CYSCREEN) };
    if screen_w <= 0 || screen_h <= 0 {
        return None;
    }
    let target_w = target_w.max(2);
    let target_h = target_h.max(2);

    // SAFETY: GDI handles are checked for null before use and released on
    // every exit path.
    unsafe {
        let screen_dc = GetDC(std::ptr::null_mut());
        if screen_dc.is_null() {
            return None;
        }
        let mem_dc = CreateCompatibleDC(screen_dc);
        if mem_dc.is_null() {
            ReleaseDC(std::ptr::null_mut(), screen_dc);
            return None;
        }
        let bitmap = CreateCompatibleBitmap(screen_dc, screen_w, screen_h);
        if bitmap.is_null() {
            DeleteDC(mem_dc);
            ReleaseDC(std::ptr::null_mut(), screen_dc);
            return None;
        }
        let old = SelectObject(mem_dc, bitmap);
        let blit_ok = BitBlt(
            mem_dc,
            0,
            0,
            screen_w,
            screen_h,
            screen_dc,
            0,
            0,
            SRCCOPY,
        );
        let mut pixels = vec![0u8; (screen_w as usize) * (screen_h as usize) * 4];
        let mut info = BitmapInfo {
            header: BitmapInfoHeader {
                size: std::mem::size_of::<BitmapInfoHeader>() as u32,
                width: screen_w,
                // Negative height -> top-down DIB, rows match our RGBA layout.
                height: -screen_h,
                planes: 1,
                bit_count: 32,
                compression: BI_RGB,
                size_image: 0,
                x_pels: 0,
                y_pels: 0,
                clr_used: 0,
                clr_important: 0,
            },
            colors: [0],
        };
        let got = if blit_ok != 0 {
            GetDIBits(
                mem_dc,
                bitmap,
                0,
                screen_h as u32,
                pixels.as_mut_ptr().cast(),
                &mut info,
                DIB_RGB_COLORS,
            )
        } else {
            0
        };
        SelectObject(mem_dc, old);
        DeleteObject(bitmap);
        DeleteDC(mem_dc);
        ReleaseDC(std::ptr::null_mut(), screen_dc);
        if got == 0 {
            return None;
        }

        // DIB stores BGRA; swap to RGBA.
        for chunk in pixels.chunks_exact_mut(4) {
            chunk.swap(0, 2);
        }

        let mut downsampled = Vec::with_capacity((target_w * target_h * 4) as usize);
        downsample(
            screen_w as u32,
            screen_h as u32,
            &pixels,
            target_w,
            target_h,
            &mut downsampled,
        );
        gaussian_blur_rgba(target_w, target_h, &mut downsampled, radius);
        Some(CapturedBackdrop {
            width: target_w,
            height: target_h,
            pixels: downsampled,
        })
    }
}

/// Block-average downsample from `src` (`src_w x src_h` RGBA) into `dst`.
///
/// Averaging source blocks avoids the aliasing a plain nearest-neighbour
/// shrink produces before the blur step.
pub fn downsample(
    src_w: u32,
    src_h: u32,
    src: &[u8],
    dst_w: u32,
    dst_h: u32,
    dst: &mut Vec<u8>,
) {
    let src_w = src_w.max(1);
    let src_h = src_h.max(1);
    let dst_w = dst_w.max(1);
    let dst_h = dst_h.max(1);
    dst.clear();
    dst.reserve((dst_w * dst_h * 4) as usize);
    for dy in 0..dst_h {
        let sy0 = (dy as u64 * src_h as u64 / dst_h as u64) as u32;
        let sy1 = (((dy as u64 + 1) * src_h as u64 / dst_h as u64) as u32).max(sy0 + 1);
        for dx in 0..dst_w {
            let sx0 = (dx as u64 * src_w as u64 / dst_w as u64) as u32;
            let sx1 = (((dx as u64 + 1) * src_w as u64 / dst_w as u64) as u32).max(sx0 + 1);
            let mut acc = [0u32; 4];
            let mut count = 0u32;
            for sy in sy0..sy1.min(src_h) {
                for sx in sx0..sx1.min(src_w) {
                    let off = ((sy * src_w + sx) * 4) as usize;
                    acc[0] += src[off] as u32;
                    acc[1] += src[off + 1] as u32;
                    acc[2] += src[off + 2] as u32;
                    acc[3] += src[off + 3] as u32;
                    count += 1;
                }
            }
            let count = count.max(1);
            for channel in acc {
                dst.push((channel / count) as u8);
            }
        }
    }
}

/// Separable Gaussian blur on an RGBA buffer in place.
///
/// `radius` clamps to a minimum of `0.5`; a radius of `0` keeps the image
/// unchanged. RGB and alpha are blurred together so semi-transparent edges
/// stay smooth.
pub fn gaussian_blur_rgba(w: u32, h: u32, rgba: &mut [u8], radius: f32) {
    let w = w.max(1);
    let h = h.max(1);
    let radius = radius.max(0.0);
    if radius < 0.01 {
        return;
    }
    let (weights, sum) = gaussian_kernel(radius);
    let radius_i = weights.len() / 2;
    let size = (w as usize) * (h as usize);
    let mut tmp = vec![0u8; size * 4];

    // Horizontal pass.
    for y in 0..h {
        for x in 0..w {
            let mut acc = [0f32; 4];
            for (offset, &weight) in weights.iter().enumerate() {
                let sx = (x as i32 + offset as i32 - radius_i as i32)
                    .clamp(0, w as i32 - 1) as u32;
                let off = ((y * w + sx) * 4) as usize;
                let k = weight / sum;
                acc[0] += rgba[off] as f32 * k;
                acc[1] += rgba[off + 1] as f32 * k;
                acc[2] += rgba[off + 2] as f32 * k;
                acc[3] += rgba[off + 3] as f32 * k;
            }
            let off = ((y * w + x) * 4) as usize;
            tmp[off] = acc[0].round().clamp(0.0, 255.0) as u8;
            tmp[off + 1] = acc[1].round().clamp(0.0, 255.0) as u8;
            tmp[off + 2] = acc[2].round().clamp(0.0, 255.0) as u8;
            tmp[off + 3] = acc[3].round().clamp(0.0, 255.0) as u8;
        }
    }

    // Vertical pass, back into `rgba`.
    for y in 0..h {
        for x in 0..w {
            let mut acc = [0f32; 4];
            for (offset, &weight) in weights.iter().enumerate() {
                let sy = (y as i32 + offset as i32 - radius_i as i32)
                    .clamp(0, h as i32 - 1) as u32;
                let off = ((sy * w + x) * 4) as usize;
                let k = weight / sum;
                acc[0] += tmp[off] as f32 * k;
                acc[1] += tmp[off + 1] as f32 * k;
                acc[2] += tmp[off + 2] as f32 * k;
                acc[3] += tmp[off + 3] as f32 * k;
            }
            let off = ((y * w + x) * 4) as usize;
            rgba[off] = acc[0].round().clamp(0.0, 255.0) as u8;
            rgba[off + 1] = acc[1].round().clamp(0.0, 255.0) as u8;
            rgba[off + 2] = acc[2].round().clamp(0.0, 255.0) as u8;
            rgba[off + 3] = acc[3].round().clamp(0.0, 255.0) as u8;
        }
    }
}

/// Gaussian convolution kernel for a given blur radius (σ ≈ radius / 2).
///
/// Returns `(weights, weight_sum)`; the caller divides by the sum so the
/// kernel stays normalised even after clipping the tap length.
#[must_use]
pub fn gaussian_kernel(radius: f32) -> (Vec<f32>, f32) {
    let sigma = (radius / 2.0).max(0.5);
    let taps = (radius * 2.0).ceil() as usize;
    let taps = taps.max(1).min(32);
    let half = taps / 2;
    let mut weights = Vec::with_capacity(taps.max(1));
    let mut sum = 0.0f32;
    for offset in 0..taps.max(1) {
        let d = offset as f32 - half as f32;
        let weight = (-d * d / (2.0 * sigma * sigma)).exp();
        weights.push(weight);
        sum += weight;
    }
    (weights, sum)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn luma(v: &[u8], index: usize) -> f32 {
        0.2126 * v[index] as f32 + 0.7152 * v[index + 1] as f32 + 0.0722 * v[index + 2] as f32
    }

    #[test]
    fn downsample_keeps_dimensions_and_rgba_channels() {
        // 2x2 source: two bright pixels, two dark pixels.
        let src = [
            255, 255, 255, 255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255, 255,
        ];
        let mut dst = Vec::new();
        downsample(2, 2, &src, 1, 1, &mut dst);
        assert_eq!(dst.len(), 4);
        // Average of two white and two black pixels.
        assert_eq!(dst[0], 127);
        assert_eq!(dst[3], 255);
    }

    #[test]
    fn blur_reduces_local_variance() {
        // A sharp checkerboard at 8x8; blurred version must have lower local
        // brightness variance than the source.
        let w = 8u32;
        let h = 8u32;
        let mut src = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let off = ((y * w + x) * 4) as usize;
                let white = (x + y) % 2 == 0;
                let value = if white { 255 } else { 0 };
                src[off] = value;
                src[off + 1] = value;
                src[off + 2] = value;
                src[off + 3] = 255;
            }
        }
        let mut blurred = src.clone();
        gaussian_blur_rgba(w, h, &mut blurred, 3.0);

        let variance = |image: &[u8]| -> f32 {
            let mean = (0..(w * h))
                .map(|i| luma(image, (i * 4) as usize))
                .sum::<f32>()
                / (w * h) as f32;
            (0..(w * h))
                .map(|i| {
                    let d = luma(image, (i * 4) as usize) - mean;
                    d * d
                })
                .sum::<f32>()
                / (w * h) as f32
        };
        assert!(
            variance(&blurred) < variance(&src),
            "blur should flatten the checkerboard"
        );
    }

    #[test]
    fn zero_radius_keeps_image_unchanged() {
        let src = vec![10u8, 20, 30, 255, 40, 50, 60, 255];
        let mut blurred = src.clone();
        gaussian_blur_rgba(2, 1, &mut blurred, 0.0);
        assert_eq!(blurred, src);
    }

    #[test]
    fn kernel_is_normalised() {
        let (weights, sum) = gaussian_kernel(4.0);
        assert!(!weights.is_empty());
        assert!(sum > 0.0);
        let total: f32 = weights.iter().sum();
        assert!((total - sum).abs() < 1e-4);
    }

    #[test]
    #[cfg(windows)]
    fn wallpaper_path_returns_string_or_none_without_panic() {
        // On a real interactive session this is Some(...); in headless CI it
        // may be None. The only requirement is no crash.
        let _ = wallpaper_path();
    }

    #[test]
    #[cfg(windows)]
    fn capture_blurred_returns_sized_buffer_or_none() {
        let captured = capture_blurred(64, 36, 3.0);
        if let Some(backdrop) = captured {
            assert_eq!(backdrop.width, 64);
            assert_eq!(backdrop.height, 36);
            assert_eq!(backdrop.pixels.len(), 64 * 36 * 4);
        }
    }
}
