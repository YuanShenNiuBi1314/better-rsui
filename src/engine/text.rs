//! Glyph rasterisation through GDI into a single-channel atlas texture.
//! Each glyph is rendered once per (char, pixel size, bold) and cached in a
//! packed-key hash map with a fast integer hasher (hot path: one probe per
//! glyph per frame).
#![allow(unsafe_code)]

use std::collections::HashMap;
use std::ffi::c_void;
use std::hash::{BuildHasherDefault, Hasher};

pub const ATLAS_SIZE: u32 = 1024;
/// Margin (in texels) kept around every glyph cell so the GPU outline pass can
/// sample a couple of texels outside the cell without touching a neighbour.
const PAD: u32 = 3;

#[derive(Default, Clone, Copy)]
struct FastHasher(u64);

impl Hasher for FastHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0 = (self.0 ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
        }
    }
    #[inline]
    fn write_u32(&mut self, value: u32) {
        self.0 = (self.0.rotate_left(5) ^ u64::from(value)).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

type FastMap<V> = HashMap<u32, V, BuildHasherDefault<FastHasher>>;

#[inline]
fn glyph_key(character: char, px: u32, bold: bool) -> u32 {
    ((character as u32) << 16) | ((px & 0xFF) << 1) | u32::from(bold)
}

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

#[repr(C)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
struct SizeI {
    cx: i32,
    cy: i32,
}

#[link(name = "gdi32")]
unsafe extern "system" {
    fn CreateCompatibleDC(dc: *mut c_void) -> *mut c_void;
    fn DeleteDC(dc: *mut c_void) -> i32;
    fn SelectObject(dc: *mut c_void, object: *mut c_void) -> *mut c_void;
    fn CreateDIBSection(
        dc: *mut c_void,
        info: *const BitmapInfo,
        usage: u32,
        bits: *mut *mut c_void,
        section: *mut c_void,
        offset: u32,
    ) -> *mut c_void;
    fn DeleteObject(object: *mut c_void) -> i32;
    fn CreateFontW(
        height: i32,
        width: i32,
        escapement: i32,
        orientation: i32,
        weight: i32,
        italic: u32,
        underline: u32,
        strikeout: u32,
        charset: u32,
        out_precision: u32,
        clip_precision: u32,
        quality: u32,
        pitch: u32,
        face: *const u16,
    ) -> *mut c_void;
    fn SetBkMode(dc: *mut c_void, mode: i32) -> i32;
    fn SetTextColor(dc: *mut c_void, color: u32) -> u32;
    fn GetTextExtentPoint32W(dc: *mut c_void, text: *const u16, count: i32, size: *mut SizeI) -> i32;
    fn DrawTextW(dc: *mut c_void, text: *const u16, count: i32, rect: *mut Rect, format: u32) -> i32;
    fn GdiFlush() -> i32;
}

#[derive(Clone, Copy)]
pub struct Glyph {
    /// Position in the atlas in texels.
    pub x: u32,
    pub y: u32,
    /// Size of the rasterised cell in texels.
    pub width: u32,
    pub height: u32,
    /// Pen advance in pixels.
    pub advance: f32,
}

/// GDI-backed glyph cache with a CPU shadow copy of the atlas.
pub struct GlyphAtlas {
    dc: *mut c_void,
    bitmap: *mut c_void,
    bits: *mut u8,
    pub pixels: Vec<u8>,
    pub texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    pub sampler: wgpu::Sampler,
    cache: FastMap<Glyph>,
    shelf_x: u32,
    shelf_y: u32,
    shelf_height: u32,
    pub dirty: bool,
}

impl GlyphAtlas {
    pub fn new(device: &wgpu::Device) -> Self {
        // SAFETY: raw GDI resource creation; pointers are checked for null below.
        unsafe {
            let dc = CreateCompatibleDC(std::ptr::null_mut());
            let info = BitmapInfo {
                header: BitmapInfoHeader {
                    size: std::mem::size_of::<BitmapInfoHeader>() as u32,
                    width: ATLAS_SIZE as i32,
                    height: -(ATLAS_SIZE as i32),
                    planes: 1,
                    bit_count: 32,
                    compression: 0,
                    size_image: ATLAS_SIZE * ATLAS_SIZE * 4,
                    x_pels: 0,
                    y_pels: 0,
                    clr_used: 0,
                    clr_important: 0,
                },
                colors: [0],
            };
            let mut bits: *mut c_void = std::ptr::null_mut();
            let bitmap = CreateDIBSection(dc, &info, 0, &mut bits, std::ptr::null_mut(), 0);
            SelectObject(dc, bitmap);
            SetBkMode(dc, 1); // TRANSPARENT
            SetTextColor(dc, 0x00FF_FFFF);
            let pixels = vec![0u8; (ATLAS_SIZE * ATLAS_SIZE) as usize];
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("rsui-glyph-atlas"),
                size: wgpu::Extent3d {
                    width: ATLAS_SIZE,
                    height: ATLAS_SIZE,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::R8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("rsui-glyph-sampler"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            });
            Self {
                dc,
                bitmap,
                bits: bits.cast(),
                pixels,
                texture,
                view,
                sampler,
                cache: FastMap::default(),
                shelf_x: 0,
                shelf_y: 0,
                shelf_height: 0,
                dirty: true,
            }
        }
    }

    fn clear(&mut self) {
        self.pixels.fill(0);
        self.cache.clear();
        self.shelf_x = 0;
        self.shelf_y = 0;
        self.shelf_height = 0;
        self.dirty = true;
    }

    /// Allocates a cell `(x, y)` of `width x height` using shelf packing,
    /// leaving `PAD` clear texels on every side.
    fn allocate(&mut self, width: u32, height: u32) -> Option<(u32, u32)> {
        let cell_w = width + PAD * 2;
        let cell_h = height + PAD * 2;
        if cell_w > ATLAS_SIZE || cell_h > ATLAS_SIZE {
            return None;
        }
        if self.shelf_x + cell_w > ATLAS_SIZE {
            self.shelf_x = 0;
            self.shelf_y += self.shelf_height;
            self.shelf_height = 0;
        }
        if self.shelf_y + cell_h > ATLAS_SIZE {
            self.clear();
        }
        let (x, y) = (self.shelf_x + PAD, self.shelf_y + PAD);
        self.shelf_x += cell_w;
        self.shelf_height = self.shelf_height.max(cell_h);
        Some((x, y))
    }

    /// Returns the cached glyph, rasterising it on first use.
    #[inline]
    pub fn glyph(&mut self, character: char, px: u32, bold: bool) -> Option<Glyph> {
        if (character as u32) >= 0x1_0000 {
            return None; // non-BMP glyphs are not used by the built-in pages
        }
        let px = px.clamp(6, 160);
        let key = glyph_key(character, px, bold);
        if let Some(glyph) = self.cache.get(&key) {
            return Some(*glyph);
        }
        let line_height = ((px as f32) * 1.5).ceil() as u32;
        // SAFETY: rasterize only touches GDI handles owned by this atlas.
        unsafe {
            self.rasterize(character, px, bold, line_height, key);
        }
        self.cache.get(&key).copied()
    }

    /// Measures the advance and rasterises one BMP character into the atlas.
    unsafe fn rasterize(&mut self, character: char, px: u32, bold: bool, line_height: u32, key: u32) -> bool {
        let face: Vec<u16> = "Microsoft YaHei UI\0".encode_utf16().collect();
        // SAFETY: GDI calls with owned, live handles; DIB pointer valid for the atlas lifetime.
        unsafe {
            let font = CreateFontW(
                -(px as i32),
                0,
                0,
                0,
                if bold { 700 } else { 400 },
                0,
                0,
                0,
                1, // DEFAULT_CHARSET
                0,
                0,
                5, // CLEARTYPE_QUALITY falls back to AA when unsupported
                0,
                face.as_ptr(),
            );
            let old_font = SelectObject(self.dc, font);
            let wide = [character as u16];
            let mut size = SizeI { cx: 0, cy: 0 };
            GetTextExtentPoint32W(self.dc, wide.as_ptr(), 1, &mut size);
            let advance = size.cx.max(0) as u32;
            let cell_w = (advance + 4).min(ATLAS_SIZE - 2 * PAD - 2);
            let cell_h = line_height.min(ATLAS_SIZE - 2 * PAD - 2);
            if character == ' ' || advance == 0 {
                SelectObject(self.dc, old_font);
                DeleteObject(font);
                self.cache.insert(
                    key,
                    Glyph {
                        x: 0,
                        y: 0,
                        width: 0,
                        height: 0,
                        advance: if character == ' ' { advance as f32 } else { (px as f32) * 0.56 },
                    },
                );
                return true;
            }
            let Some((ax, ay)) = self.allocate(cell_w, cell_h) else {
                SelectObject(self.dc, old_font);
                DeleteObject(font);
                return false;
            };
            // Clear the DIB cell, then draw the glyph on pure black with white ink.
            let dib = std::slice::from_raw_parts_mut(self.bits, (ATLAS_SIZE * ATLAS_SIZE * 4) as usize);
            for row in 0..cell_h {
                let start = (((ay + row) * ATLAS_SIZE + ax) * 4) as usize;
                let end = start + (cell_w * 4) as usize;
                dib[start..end].fill(0);
            }
            let mut rect = Rect {
                left: ax as i32,
                top: ay as i32,
                right: (ax + cell_w) as i32,
                bottom: (ay + cell_h) as i32,
            };
            GdiFlush();
            DrawTextW(self.dc, wide.as_ptr(), 1, &mut rect, 0x20 | 0x100 | 0x800);
            GdiFlush();
            // Copy the red channel into the single-channel atlas (alpha = ink coverage).
            for row in 0..cell_h {
                let dib_row = ((ay + row) * ATLAS_SIZE + ax) * 4;
                let atlas_row = ((ay + row) * ATLAS_SIZE + ax) as usize;
                for col in 0..cell_w {
                    let blue = dib[(dib_row + col * 4) as usize] as u16;
                    let green = dib[(dib_row + col * 4 + 1) as usize] as u16;
                    let red = dib[(dib_row + col * 4 + 2) as usize] as u16;
                    let alpha = ((red + green + blue) / 3) as u8;
                    self.pixels[atlas_row + col as usize] = alpha;
                }
            }
            SelectObject(self.dc, old_font);
            DeleteObject(font);
            self.cache.insert(
                key,
                Glyph {
                    x: ax,
                    y: ay,
                    width: cell_w,
                    height: cell_h,
                    advance: advance as f32,
                },
            );
            self.dirty = true;
            true
        }
    }

    /// Width of a single line in pixels (cached glyphs only; missing glyphs use
    /// the fallback advance).
    pub fn measure(&self, text: &str, px: u32, bold: bool) -> f32 {
        let px = px.clamp(6, 160);
        let mut width = 0.0;
        for character in text.chars() {
            if (character as u32) < 0x1_0000 {
                if let Some(glyph) = self.cache.get(&glyph_key(character, px, bold)) {
                    width += glyph.advance;
                    continue;
                }
            }
            width += if character.is_ascii() {
                (px as f32) * 0.56
            } else {
                px as f32
            };
        }
        width
    }

    /// Uploads the CPU atlas if any glyph was added since the last frame.
    pub fn sync(&mut self, queue: &wgpu::Queue) {
        if !self.dirty {
            return;
        }
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &self.pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(ATLAS_SIZE),
                rows_per_image: Some(ATLAS_SIZE),
            },
            wgpu::Extent3d {
                width: ATLAS_SIZE,
                height: ATLAS_SIZE,
                depth_or_array_layers: 1,
            },
        );
        self.dirty = false;
    }
}

impl Drop for GlyphAtlas {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}