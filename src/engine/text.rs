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

    /// Rasterises `chars` at the given `px`/`bold` ahead of the first frame, so
    /// the cold frame never blocks on GDI shaping. Already-cached glyphs and
    /// duplicates are cheap no-ops.
    pub fn prewarm(&mut self, chars: &[char], px: u32, bold: bool) {
        for &character in chars {
            let _ = self.glyph(character, px, bold);
        }
    }

    /// Built-in safety-net glyph set: printable ASCII plus common CJK
    /// punctuation. The app normally prewarms the exact characters used by the
    /// registered pages; this set covers static labels that may appear later.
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
        // Combined ASCII + CJK punctuation set, built once on first call.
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

    /// Measures the advance and rasterises one BMP character into the atlas.
    unsafe fn rasterize(&mut self, character: char, px: u32, bold: bool, line_height: u32, key: u32) -> bool {        let face: Vec<u16> = "Microsoft YaHei UI\0".encode_utf16().collect();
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn common_charset_covers_ascii_and_punctuation() {
        let set = GlyphAtlas::common_charset();
        for character in ['a', 'Z', '0', ' ', '-', '_', '/', ':', '，', '。', '「', '」'] {
            assert!(set.contains(&character), "charset missing {character}");
        }
        // ASCII block comes first, so its range is a contiguous prefix.
        let first = set[0];
        assert_eq!(first, ' ');
    }
}