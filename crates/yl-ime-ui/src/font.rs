//! 字体：找到一款能显示中文的系统字体，把字形光栅成覆盖度并缓存。
//!
//! 不做整段文字整形（中文没有连字、没有复杂脚本），逐字取字形即可，
//! 这样既省掉一个重型依赖，也让候选窗的宽度计算完全可控。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use ab_glyph::{Font, FontArc, PxScale, ScaleFont};

#[derive(Debug, thiserror::Error)]
pub enum FontError {
    #[error("找不到可用字体，请用 YL_IME_FONT 指定字体文件")]
    NotFound,
    #[error("字体加载失败 {path}: {reason}")]
    Load { path: PathBuf, reason: String },
}

struct RenderedGlyph {
    advance: f32,
    width: u32,
    height: u32,
    offset_x: i32,
    offset_y: i32,
    coverage: Vec<f32>,
}

pub struct Fonts {
    face: FontArc,
    scale: PxScale,
    ascent: f32,
    descent: f32,
    px_key: u32,
    cache: HashMap<char, RenderedGlyph>,
}

const CANDIDATES: &[&str] = &[
    "/usr/share/fonts/adobe-source-han-sans/SourceHanSansCN-Regular.otf",
    "/usr/share/fonts/opentype/noto/NotoSansCJKsc-Regular.otf",
    "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
    "/usr/share/fonts/Adwaita/AdwaitaSans-Regular.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
];

impl Fonts {
    pub fn load(path: Option<&Path>, px: f32) -> Result<Self, FontError> {
        let face = match path {
            Some(path) => load_face(path)?,
            None => load_first_available()?,
        };
        let mut fonts = Self {
            face,
            scale: PxScale::from(px),
            ascent: 0.0,
            descent: 0.0,
            px_key: 0,
            cache: HashMap::new(),
        };
        fonts.set_px(px);
        Ok(fonts)
    }

    pub fn set_px(&mut self, px: f32) {
        let key = (px * 16.0).round() as u32;
        if key == self.px_key {
            return;
        }
        self.px_key = key;
        self.scale = PxScale::from(px);
        let scaled = self.face.as_scaled(self.scale);
        self.ascent = scaled.ascent();
        self.descent = scaled.descent();
        self.cache.clear();
    }

    pub fn ascent(&self) -> f32 {
        self.ascent
    }

    pub fn descent(&self) -> f32 {
        self.descent
    }

    pub fn line_height(&self) -> f32 {
        self.ascent - self.descent
    }

    pub fn measure(&mut self, text: &str) -> f32 {
        let mut width = 0.0;
        for ch in text.chars() {
            self.ensure(ch);
            width += self.cache[&ch].advance;
        }
        width
    }

    /// 返回本次绘制的推进量。
    pub fn draw(
        &mut self,
        bitmap: &mut super::Bitmap,
        text: &str,
        x: f32,
        baseline: f32,
        color: u32,
    ) -> f32 {
        let mut pen = x;
        for ch in text.chars() {
            self.ensure(ch);
            let glyph = &self.cache[&ch];
            if glyph.width > 0 && glyph.height > 0 {
                bitmap.draw_glyph(
                    pen,
                    baseline,
                    glyph.width,
                    glyph.height,
                    glyph.offset_x,
                    glyph.offset_y,
                    &glyph.coverage,
                    color,
                );
            }
            pen += glyph.advance;
        }
        pen - x
    }

    fn ensure(&mut self, ch: char) {
        if self.cache.contains_key(&ch) {
            return;
        }
        let id = self.face.glyph_id(ch);
        let advance = self.face.as_scaled(self.scale).h_advance(id);
        let glyph = id.with_scale(self.scale);
        let rendered = match self.face.outline_glyph(glyph) {
            None => RenderedGlyph {
                advance,
                width: 0,
                height: 0,
                offset_x: 0,
                offset_y: 0,
                coverage: Vec::new(),
            },
            Some(outline) => {
                let bounds = outline.px_bounds();
                let width = bounds.width().ceil().max(0.0) as u32;
                let height = bounds.height().ceil().max(0.0) as u32;
                let mut coverage = vec![0.0; (width as usize) * (height as usize)];
                if width > 0 && height > 0 {
                    outline.draw(|gx, gy, value| {
                        let (gx, gy) = (gx, gy);
                        if gx < width && gy < height {
                            coverage[(gy * width + gx) as usize] = value;
                        }
                    });
                }
                RenderedGlyph {
                    advance,
                    width,
                    height,
                    offset_x: bounds.min.x.floor() as i32,
                    offset_y: bounds.min.y.floor() as i32,
                    coverage,
                }
            }
        };
        self.cache.insert(ch, rendered);
    }
}

fn load_first_available() -> Result<FontArc, FontError> {
    if let Ok(path) = std::env::var("YL_IME_FONT") {
        return load_face(Path::new(&path));
    }
    for candidate in CANDIDATES {
        let path = Path::new(candidate);
        if path.exists() {
            if let Ok(face) = load_face(path) {
                return Ok(face);
            }
        }
    }
    Err(FontError::NotFound)
}

fn load_face(path: &Path) -> Result<FontArc, FontError> {
    let bytes = std::fs::read(path).map_err(|e| FontError::Load {
        path: path.to_path_buf(),
        reason: e.to_string(),
    })?;
    FontArc::try_from_vec(bytes).map_err(|e| FontError::Load {
        path: path.to_path_buf(),
        reason: e.to_string(),
    })
}
