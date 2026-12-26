//! Glyph rasterisation through FreeType + fontconfig into a single-channel
//! atlas texture (the Linux counterpart of the GDI atlas in `text.rs`).
//!
//! The font is discovered at runtime through fontconfig (`sans:lang=zh` for
//! regular, `sans:weight=bold:lang=zh` for bold) so no font file is bundled.
//! Layout of the FreeType structs is pinned to the system library ABI for
//! x86_64 (offsets verified against the headers of FreeType 2.11); everything
//! else (atlas packing, cache keys, texture format) matches the GDI backend.
#![allow(unsafe_code)]
#![allow(missing_docs)]

use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_int, c_uint, c_void};
use std::hash::{BuildHasherDefault, Hasher};

pub const ATLAS_SIZE: u32 = 2048;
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

// ---------------------------------------------------------------------------
// FreeType / fontconfig FFI
// ---------------------------------------------------------------------------

#[link(name = "freetype")]
unsafe extern "C" {
    fn FT_Init_FreeType(library: *mut *mut c_void) -> c_int;
    fn FT_Done_FreeType(library: *mut c_void) -> c_int;
    fn FT_New_Face(
        library: *mut c_void,
        filepath: *const c_char,
        face_index: isize,
        face: *mut *mut c_void,
    ) -> c_int;
    fn FT_Done_Face(face: *mut c_void) -> c_int;
    fn FT_Set_Pixel_Sizes(face: *mut c_void, pixel_width: c_uint, pixel_height: c_uint) -> c_int;
    fn FT_Load_Char(face: *mut c_void, char_code: u64, load_flags: i32) -> c_int;
}

#[link(name = "fontconfig")]
unsafe extern "C" {
    fn FcInitLoadConfigAndFonts() -> *mut c_void;
    fn FcConfigDestroy(config: *mut c_void);
    fn FcNameParse(name: *const u8) -> *mut c_void;
    fn FcConfigSubstitute(config: *mut c_void, pattern: *mut c_void, kind: c_int) -> c_int;
    fn FcDefaultSubstitute(pattern: *mut c_void);
    fn FcFontMatch(config: *mut c_void, pattern: *mut c_void, result: *mut c_int) -> *mut c_void;
    fn FcPatternGetString(
        pattern: *mut c_void,
        object: *const u8,
        n: c_int,
        value: *mut *mut u8,
    ) -> c_int;
    fn FcPatternGetInteger(pattern: *mut c_void, object: *const u8, n: c_int, value: *mut c_int) -> c_int;
    fn FcPatternDestroy(pattern: *mut c_void);
}

const FT_LOAD_RENDER: i32 = 4;
const FC_MATCH_PATTERN: c_int = 0;

// Verified against FreeType 2.11 x86_64 headers (see `docs/ENGINE_API.md`).
const FACE_GLYPH_OFFSET: usize = 152;
const FACE_SIZE_OFFSET: usize = 160;
const SIZE_METRICS_ASCENDER_OFFSET: usize = 24;
const SLOT_ADVANCE_OFFSET: usize = 128;
const SLOT_METRICS_HORI_ADVANCE_OFFSET: usize = 80;
const SLOT_BITMAP_ROWS_OFFSET: usize = 152;
const SLOT_BITMAP_WIDTH_OFFSET: usize = 156;
const SLOT_BITMAP_PITCH_OFFSET: usize = 160;
const SLOT_BITMAP_BUFFER_OFFSET: usize = 168;
const SLOT_BITMAP_LEFT_OFFSET: usize = 192;
const SLOT_BITMAP_TOP_OFFSET: usize = 196;

/// Resolves a fontconfig pattern to `(path, face_index)`.
fn match_font(pattern: &str) -> Option<(String, isize)> {
    let mut name = pattern.as_bytes().to_vec();
    name.push(0);
    let file_name = b"file\0".to_vec();
    let index_name = b"index\0".to_vec();
    // SAFETY: every pointer passed outlives its call; fontconfig patterns are checked.
    unsafe {
        let config = FcInitLoadConfigAndFonts();
        if config.is_null() {
            return None;
        }
        let pat = FcNameParse(name.as_ptr());
        if pat.is_null() {
            FcConfigDestroy(config);
            return None;
        }
        FcConfigSubstitute(config, pat, FC_MATCH_PATTERN);
        FcDefaultSubstitute(pat);
        let mut result = 0;
        let matched = FcFontMatch(config, pat, &mut result);
        if matched.is_null() {
            FcPatternDestroy(pat);
            FcConfigDestroy(config);
            return None;
        }
        let mut file_ptr: *mut u8 = std::ptr::null_mut();
        let ok = FcPatternGetString(matched, file_name.as_ptr(), 0, &mut file_ptr) == 0
            && !file_ptr.is_null();
        let path = if ok {
            CStr::from_ptr(file_ptr.cast::<c_char>())
                .to_str()
                .ok()
                .map(str::to_owned)
        } else {
            None
        };
        let mut index = 0;
        let _ = FcPatternGetInteger(matched, index_name.as_ptr(), 0, &mut index);
        FcPatternDestroy(matched);
        FcPatternDestroy(pat);
        FcConfigDestroy(config);
        path.map(|path| (path, index as isize))
    }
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

/// FreeType-backed glyph cache with a CPU shadow copy of the atlas.
pub struct GlyphAtlas {
    library: *mut c_void,
    regular: *mut c_void,
    bold: *mut c_void,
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
        let (library, regular, bold) = load_faces();
        Self {
            library,
            regular,
            bold,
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

    fn clear(&mut self) {
        self.pixels.fill(0);
        self.cache.clear();
        self.shelf_x = 0;
        self.shelf_y = 0;
        self.shelf_height = 0;
        self.dirty = true;
    }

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
            return None;
        }
        let px = px.clamp(6, 160);
        let key = glyph_key(character, px, bold);
        if let Some(glyph) = self.cache.get(&key) {
            return Some(*glyph);
        }
        let line_height = ((px as f32) * 1.5).ceil() as u32;
        // SAFETY: rasterize only touches FreeType faces owned by this atlas.
        let _ = unsafe { self.rasterize(character, px, bold, line_height, key) };
        self.cache.get(&key).copied()
    }

    /// Rasterises `chars` at the given `px`/`bold` ahead of the first frame.
    pub fn prewarm(&mut self, chars: &[char], px: u32, bold: bool) {
        for &character in chars {
            let _ = self.glyph(character, px, bold);
        }
    }

    /// Built-in safety-net glyph set (shared with the Windows backend).
    pub fn common_charset() -> &'static [char] {
        const ASCII: &[char] = &[
            ' ', '!', '"', '#', '$', '%', '&', '\'', '(', ')', '*', '+', ',', '-', '.', '/', '0', '1',
            '2', '3', '4', '5', '6', '7', '8', '9', ':', ';', '<', '=', '>', '?', '@', 'A', 'B',
            'C', 'D', 'E', 'F', 'G', 'H', 'I', 'J', 'K', 'L', 'M', 'N', 'O', 'P', 'Q', 'R', 'S',
            'T', 'U', 'V', 'W', 'X', 'Y', 'Z', '[', '\\', ']', '^', '_', '`', 'a', 'b', 'c', 'd',
            'e', 'f', 'g', 'h', 'i', 'j', 'k', 'l', 'm', 'n', 'o', 'p', 'q', 'r', 's', 't', 'u',
            'v', 'w', 'x', 'y', 'z', '{', '|', '}', '~',
        ];
        const CJK: &[char] = &[
            '·', '—', '…', '、', '。', '「', '」', '（', '）', '，', '：', '；', '？',
            '一', '三', '上', '下', '不', '中', '为', '主', '之', '也', '事', '五', '产',
            '亮', '什', '从', '令', '以', '们', '件', '任', '份', '会', '位', '体', '何',
            '作', '你', '使', '例', '保', '倍', '值', '停', '像', '充', '先', '光', '入',
            '全', '共', '关', '内', '册', '再', '写', '击', '出', '分', '切', '划', '列',
            '删', '别', '到', '制', '前', '剩', '力', '功', '加', '动', '包', '化', '区',
            '十', '半', '单', '卡', '即', '卸', '历', '压', '原', '去', '反', '发', '变',
            '口', '句', '只', '可', '台', '右', '号', '各', '同', '名', '后', '向', '启',
            '命', '和', '器', '四', '回', '图', '圆', '在', '地', '场', '块', '域', '填',
            '增', '声', '处', '复', '多', '大', '央', '失', '套', '好', '如', '字', '存',
            '它', '完', '定', '实', '室', '容', '宽', '对', '导', '小', '就', '局', '层',
            '展', '属', '工', '左', '已', '布', '带', '帧', '席', '常', '并', '序', '应',
            '底', '度', '座', '建', '开', '式', '张', '弹', '归', '当', '录', '形', '得',
            '心', '志', '态', '性', '恢', '悬', '意', '感', '成', '我', '或', '所', '手',
            '才', '打', '把', '投', '折', '拖', '择', '持', '挂', '指', '按', '挡', '挤',
            '换', '据', '掉', '排', '接', '控', '推', '描', '提', '插', '播', '支', '收',
            '改', '放', '效', '敏', '数', '整', '文', '新', '方', '旋', '无', '日', '时',
            '明', '星', '是', '显', '景', '暂', '暗', '暮', '曲', '更', '最', '有', '未',
            '本', '杂', '材', '条', '来', '松', '板', '极', '构', '果', '架', '染', '柔',
            '查', '柱', '标', '栏', '树', '样', '核', '根', '格', '框', '桌', '检', '模',
            '横', '次', '欢', '止', '正', '步', '段', '母', '每', '比', '毛', '毫', '永',
            '求', '没', '法', '注', '浅', '浮', '海', '消', '淡', '深', '清', '渐', '滑',
            '滤', '点', '然', '照', '片', '版', '牌', '物', '特', '状', '独', '环', '现',
            '玻', '球', '璃', '生', '用', '由', '画', '留', '的', '盘', '直', '相', '看',
            '真', '着', '知', '矩', '研', '硬', '确', '示', '离', '种', '秒', '称', '移',
            '程', '空', '突', '窗', '立', '等', '筛', '签', '简', '算', '箱', '类', '糊',
            '系', '约', '线', '组', '细', '绑', '结', '绕', '绘', '给', '统', '继', '续',
            '缀', '缓', '编', '缘', '缩', '网', '置', '者', '耐', '背', '能', '自', '色',
            '节', '药', '荷', '菜', '落', '蓝', '薄', '虚', '行', '衡', '表', '装', '西',
            '要', '见', '视', '览', '角', '触', '计', '认', '记', '设', '证', '试', '该',
            '请', '读', '调', '负', '质', '走', '起', '跑', '跟', '跨', '跳', '车', '轨',
            '转', '软', '载', '辑', '输', '边', '过', '迎', '近', '还', '这', '进', '远',
            '连', '追', '退', '选', '透', '递', '通', '遍', '道', '遮', '邻', '部', '都',
            '配', '里', '重', '量', '针', '钮', '错', '锚', '键', '闭', '间', '阻', '除',
            '随', '集', '需', '静', '非', '靠', '面', '页', '顶', '顺', '预', '频', '题',
            '颜', '风', '飞', '首', '驱', '验', '高', '黑', '默', '鼠', '齐',
        ];
        static CHARSET: std::sync::OnceLock<Vec<char>> = std::sync::OnceLock::new();
        CHARSET
            .get_or_init(|| {
                let mut combined = Vec::with_capacity(ASCII.len() + CJK.len());
                combined.extend_from_slice(ASCII);
                combined.extend_from_slice(CJK);
                combined
            })
            .as_slice()
    }

    /// Measures the advance and rasterises one character into the atlas.
    unsafe fn rasterize(
        &mut self,
        character: char,
        px: u32,
        bold: bool,
        line_height: u32,
        key: u32,
    ) -> bool {
        let face = if bold && !self.bold.is_null() {
            self.bold
        } else {
            self.regular
        };
        if face.is_null() {
            return false;
        }
        // SAFETY: `face` is an owned, live FT_Face; sizes are clamped by caller.
        unsafe {
            if FT_Set_Pixel_Sizes(face, 0, px) != 0 {
                return false;
            }
            let loaded = FT_Load_Char(face, character as u64, FT_LOAD_RENDER) == 0;
            let (advance, slot_data): (f32, Option<*const u8>) = if loaded {
                let slot = *((face as *const u8).add(FACE_GLYPH_OFFSET) as *const *const u8);
                if slot.is_null() {
                    (px as f32 * 0.56, None)
                } else {
                    let linear = *(slot.add(SLOT_ADVANCE_OFFSET) as *const i64);
                    let hori = *(slot.add(SLOT_METRICS_HORI_ADVANCE_OFFSET) as *const i64) / 64;
                    let advance = if linear > 0 { linear as f32 / 64.0 } else { hori as f32 };
                    (advance, Some(slot))
                }
            } else {
                (px as f32 * 0.56, None)
            };
            let advance_px = advance.round().max(0.0) as u32;
            let cell_w = (advance_px + 4).min(ATLAS_SIZE - 2 * PAD - 2);
            let cell_h = line_height.min(ATLAS_SIZE - 2 * PAD - 2);
            if character == ' ' || advance_px == 0 || cell_w == 0 || slot_data.is_none() {
                self.cache.insert(
                    key,
                    Glyph {
                        x: 0,
                        y: 0,
                        width: 0,
                        height: 0,
                        advance: if character == ' ' { advance } else { px as f32 * 0.56 },
                    },
                );
                return true;
            }
            let Some((ax, ay)) = self.allocate(cell_w, cell_h) else {
                return false;
            };
            // Clear the cell in the single-channel atlas.
            for row in 0..cell_h {
                let start = ((ay + row) * ATLAS_SIZE + ax) as usize;
                self.pixels[start..start + cell_w as usize].fill(0);
            }
            // Vertical placement: baseline = ascender of the scaled face.
            let size = *((face as *const u8).add(FACE_SIZE_OFFSET) as *const *const u8);
            let ascent = if size.is_null() {
                px as f32 * 0.86
            } else {
                let value = *(size.add(SIZE_METRICS_ASCENDER_OFFSET) as *const i64);
                value as f32 / 64.0
            };
            let baseline = ascent.round().clamp(1.0, cell_h as f32 - 1.0) as i32;
            let slot = slot_data.unwrap_or(std::ptr::null());
            if !slot.is_null() {
                let rows = *(slot.add(SLOT_BITMAP_ROWS_OFFSET) as *const u32);
                let width = *(slot.add(SLOT_BITMAP_WIDTH_OFFSET) as *const u32);
                let pitch = *(slot.add(SLOT_BITMAP_PITCH_OFFSET) as *const i32);
                let buffer = *(slot.add(SLOT_BITMAP_BUFFER_OFFSET) as *const *const u8);
                let left = *(slot.add(SLOT_BITMAP_LEFT_OFFSET) as *const i32);
                let top = *(slot.add(SLOT_BITMAP_TOP_OFFSET) as *const i32);
                if !buffer.is_null() && rows > 0 && width > 0 {
                    let stride = pitch.unsigned_abs() as usize;
                    let start_x = left.max(0);
                    let start_y = baseline - top;
                    for row in 0..rows as i32 {
                        let dst_y = start_y + row;
                        if dst_y < 0 || dst_y >= cell_h as i32 {
                            continue;
                        }
                        let src_row = if pitch >= 0 { row as usize } else { (rows as i32 - 1 - row) as usize };
                        for col in 0..width as i32 {
                            let dst_x = start_x + col;
                            if dst_x < 0 || dst_x >= cell_w as i32 {
                                continue;
                            }
                            let coverage = *buffer.add(src_row * stride + col as usize);
                            let index = ((ay + dst_y as u32) * ATLAS_SIZE + ax + dst_x as u32) as usize;
                            self.pixels[index] = self.pixels[index].max(coverage);
                        }
                    }
                }
            }
            self.cache.insert(
                key,
                Glyph {
                    x: ax,
                    y: ay,
                    width: cell_w,
                    height: cell_h,
                    advance,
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

/// Initialises FreeType and loads the regular + bold CJK faces.
fn load_faces() -> (*mut c_void, *mut c_void, *mut c_void) {
    // SAFETY: standard library init; all handles checked and owned by the atlas.
    unsafe {
        let mut library: *mut c_void = std::ptr::null_mut();
        if FT_Init_FreeType(&mut library) != 0 {
            return (std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
        }
        let regular = open_face(library, "sans:lang=zh");
        let bold = open_face(library, "sans:weight=bold:lang=zh");
        (library, regular, bold)
    }
}

unsafe fn open_face(library: *mut c_void, pattern: &str) -> *mut c_void {
    let Some((path, index)) = match_font(pattern) else {
        return std::ptr::null_mut();
    };
    let Ok(c_path) = CString::new(path) else {
        return std::ptr::null_mut();
    };
    let mut face: *mut c_void = std::ptr::null_mut();
    // SAFETY: `c_path` is NUL-terminated and `library` is live.
    unsafe {
        if FT_New_Face(library, c_path.as_ptr(), index, &mut face) != 0 {
            return std::ptr::null_mut();
        }
    }
    face
}

impl Drop for GlyphAtlas {
    fn drop(&mut self) {
        // SAFETY: handles are owned by this atlas and null-checked.
        unsafe {
            if !self.regular.is_null() {
                FT_Done_Face(self.regular);
            }
            if !self.bold.is_null() {
                FT_Done_Face(self.bold);
            }
            if !self.library.is_null() {
                FT_Done_FreeType(self.library);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn common_charset_covers_ascii_and_punctuation() {
        let set = GlyphAtlas::common_charset();
        for character in ['a', 'Z', '0', ' ', '-', '_', '/', ':', '，', '。', '「', '」'] {
            assert!(set.contains(&character), "charset missing {character}");
        }
        assert_eq!(set[0], ' ');
    }

    #[test]
    fn fontconfig_resolves_a_font() {
        let matched = match_font("sans:lang=zh");
        assert!(matched.is_some(), "fontconfig must resolve a CJK sans font");
    }
}

#[cfg(test)]
mod atlas_tests {
    use super::*;

    #[test]
    fn atlas_rasterizes_ascii_and_cjk() {
        let descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
        let instance = wgpu::Instance::new(descriptor);
        let Some(adapter) = crate::engine::gpu::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
            apply_limit_buckets: false,
        })).ok() else {
            return;
        };
        let (device, _queue) = crate::engine::gpu::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("text-unix-test"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::default(),
            experimental_features: wgpu::ExperimentalFeatures::disabled(),
            memory_hints: wgpu::MemoryHints::default(),
            trace: wgpu::Trace::Off,
        })).expect("device");
        let mut atlas = GlyphAtlas::new(&device);
        assert!(!atlas.regular.is_null(), "regular face must load");
        for ch in ['A', 'g', '中'] {
            let glyph = atlas.glyph(ch, 16, false).expect("glyph");
            assert!(glyph.width > 0 && glyph.advance > 0.0, "glyph {ch} empty: {} {}", glyph.width, glyph.advance);
        }
        assert!(atlas.pixels.iter().any(|&pixel| pixel > 0), "atlas must contain ink");
        let measured = atlas.measure("Ag中", 16, false);
        assert!(measured > 16.0, "measure {measured}");
    }
}
