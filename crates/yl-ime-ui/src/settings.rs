//! 候选窗外观设置浮层。
//!
//! 四样可调：面板底色、候选色、不透明度、字号。两种底色各一排色板，点击即生效；
//! 不透明度与字号各一条滑杆，拖动实时生效。
//!
//! 浮层用当前底色绘制，所见即候选窗最终效果，无需额外预览；文字与轨道颜色按
//! 底色亮度反算，深色底同样可读。不透明度只作用于候选窗，浮层自身始终不透明，
//! 否则拖动滑杆时浮层文字会跟着变淡。

use crate::canvas::Bitmap;
use crate::font::{FontError, Fonts};
use crate::theme::Theme;

/// 面板底色预设：一格浅色、三格深色。
pub const PRESETS: [[u8; 3]; 4] = [
    [243, 237, 247],
    [43, 45, 49],
    [24, 26, 32],
    [30, 41, 59],
];

/// 候选色预设。第 0 格是 `None`，表示跟随面板底色自动推导。
pub const ACCENT_PRESETS: [Option<[u8; 3]>; 4] = [
    None,
    Some([201, 153, 60]),
    Some([178, 84, 132]),
    Some([94, 98, 112]),
];

const WIDTH: f32 = 340.0;
const PAD: f32 = 18.0;
const SIDE_PAD: f32 = 22.0;
const TITLE_H: f32 = 22.0;
const GAP_TITLE: f32 = 12.0;
/// 色板高度与圆角；宽度按面板宽均分，方块样式与文本编辑器的选色一致。
const SWATCH_H: f32 = 44.0;
const SWATCH_RADIUS: f32 = 12.0;
const SWATCH_GAP: f32 = 10.0;
/// 选中色板右下角对勾标记的直径。
const BADGE: f32 = 16.0;
/// 每排色板的格数。
const SWATCH_COLS: usize = PRESETS.len();
/// 两排色板各自的标签。
const SWATCH_LABELS: [&str; 2] = ["面板底色", "候选色"];
const GAP_SWATCH: f32 = 18.0;
const LABEL_H: f32 = 20.0;
const GAP_LABEL: f32 = 8.0;
const SLIDER_H: f32 = 38.0;
const TRACK_H: f32 = 18.0;
const HANDLE_W: f32 = 5.0;
const HANDLE_H: f32 = 34.0;
const GAP_SLIDER: f32 = 18.0;
/// 滑杆条数。
const SLIDERS: usize = 2;
const FONT_PX: f32 = 16.0;

/// 指针落在浮层的哪一块。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    /// 面板底色色板。
    Swatch(usize),
    /// 选中块底色色板。
    AccentSwatch(usize),
    /// 不透明度滑杆。
    Opacity,
    /// 字号滑杆。
    Font,
}

#[derive(Clone, Copy, Debug, Default)]
struct Rect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl Rect {
    fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}

struct Layout {
    /// 面板底色色板。
    swatches: [Rect; SWATCH_COLS],
    /// 选中块底色色板。
    accents: [Rect; SWATCH_COLS],
    /// 两条滑杆：0 不透明度，1 字号。
    tracks: [Rect; SLIDERS],
    /// 各滑杆标签行的顶边。
    labels: [f32; SLIDERS],
    /// 各排色板标签行的顶边。
    swatch_labels: [f32; 2],
    height: f32,
}

impl Layout {
    fn new() -> Self {
        let mut y = PAD + TITLE_H + GAP_TITLE;
        let mut swatch_labels = [0.0f32; 2];
        swatch_labels[0] = y;
        y += LABEL_H + GAP_LABEL;
        let swatches = swatch_row(&mut y);
        swatch_labels[1] = y;
        y += LABEL_H + GAP_LABEL;
        let accents = swatch_row(&mut y);

        // 滑杆上下排：先不透明度后字号，标签在各自轨道上方。
        let mut labels = [0.0f32; SLIDERS];
        let mut tracks = [Rect {
            x: SIDE_PAD,
            y: 0.0,
            w: WIDTH - SIDE_PAD * 2.0,
            h: TRACK_H,
        }; SLIDERS];
        for index in 0..SLIDERS {
            labels[index] = y;
            y += LABEL_H + GAP_LABEL;
            tracks[index].y = y + (SLIDER_H - TRACK_H) / 2.0;
            y += SLIDER_H;
            if index + 1 < SLIDERS {
                y += GAP_SLIDER;
            }
        }
        let height = y + PAD;
        Self {
            swatches,
            accents,
            tracks,
            labels,
            swatch_labels,
            height,
        }
    }
}

/// 一排色板，撑满两侧留白；顶边取 `*y`，返回前把 `*y` 推到该排下方。
fn swatch_row(y: &mut f32) -> [Rect; SWATCH_COLS] {
    let span = WIDTH - SIDE_PAD * 2.0;
    let cell = (span - (SWATCH_COLS as f32 - 1.0) * SWATCH_GAP) / SWATCH_COLS as f32;
    let rects = std::array::from_fn(|index| Rect {
        x: SIDE_PAD + index as f32 * (cell + SWATCH_GAP),
        y: *y,
        w: cell,
        h: SWATCH_H,
    });
    *y += SWATCH_H + GAP_SWATCH;
    rects
}

pub struct Settings {
    fonts: Fonts,
    layout: Layout,
    /// 跨帧复用的画布：尺寸不变时省掉逐帧分配与清零。
    canvas: Bitmap,
}

impl Settings {
    pub fn new() -> Result<Self, FontError> {
        Self::with_font(None)
    }

    pub fn with_font(path: Option<&std::path::Path>) -> Result<Self, FontError> {
        let fonts = Fonts::load(path, FONT_PX)?;
        Ok(Self {
            fonts,
            layout: Layout::new(),
            canvas: Bitmap::new(1, 1),
        })
    }

    /// 浮层像素尺寸。高度由布局常量算出。
    pub fn size(&self, scale: f32) -> (u32, u32) {
        let scale = scale.max(1.0);
        (
            (WIDTH * scale).round() as u32,
            (self.layout.height * scale).round() as u32,
        )
    }

    /// 浮层内的命中测试，坐标是表面本地像素。
    pub fn hit(&self, x: f32, y: f32, scale: f32) -> Option<Hit> {
        let scale = scale.max(1.0);
        let x = x / scale;
        let y = y / scale;
        if let Some(index) = self
            .layout
            .swatches
            .iter()
            .position(|rect| rect.contains(x, y))
        {
            return Some(Hit::Swatch(index));
        }
        if let Some(index) = self
            .layout
            .accents
            .iter()
            .position(|rect| rect.contains(x, y))
        {
            return Some(Hit::AccentSwatch(index));
        }
        // 滑杆命中区比轨道高，轨道本身太窄不好点。
        for (index, hit) in [Hit::Opacity, Hit::Font].into_iter().enumerate() {
            let track = self.layout.tracks[index];
            let slider = Rect {
                y: track.y - (SLIDER_H - TRACK_H) / 2.0,
                h: SLIDER_H,
                ..track
            };
            if slider.contains(x, y) {
                return Some(hit);
            }
        }
        None
    }

    /// 不透明度滑杆上的横坐标换算成不透明度。
    pub fn opacity_at(&self, x: f32, scale: f32) -> f32 {
        self.fraction(self.layout.tracks[0], x, scale)
    }

    /// 字号滑杆的横坐标换算成字号（像素），取整。
    pub fn font_at(&self, x: f32, scale: f32) -> f32 {
        let fraction = self.fraction(self.layout.tracks[1], x, scale);
        let span = Theme::FONT_MAX - Theme::FONT_MIN;
        (Theme::FONT_MIN + span * fraction).round()
    }

    /// 横坐标在轨道上的比例，越界夹住。
    fn fraction(&self, track: Rect, x: f32, scale: f32) -> f32 {
        let scale = scale.max(1.0);
        ((x / scale - track.x) / track.w).clamp(0.0, 1.0)
    }

    /// 画一帧浮层。`theme` 提供底色，其余颜色按底色亮度反算。
    ///
    /// 画布跨帧复用，只有尺寸变化时才重建。浮层始终不透明：不透明度只作用于
    /// 候选窗，浮层跟着变淡会让滑杆上的文字看不清。
    pub fn render(
        &mut self,
        theme: &Theme,
        hover: Option<Hit>,
        dragging: bool,
        scale: f32,
    ) -> &Bitmap {
        let scale = scale.max(1.0);
        self.fonts.set_px(FONT_PX * scale);
        let width = (WIDTH * scale).round();
        let height = (self.layout.height * scale).round();
        let (px_w, px_h) = (width as u32, height as u32);
        if self.canvas.width != px_w || self.canvas.height != px_h {
            self.canvas = Bitmap::new(px_w, px_h);
        }
        let bitmap = &mut self.canvas;
        // 上一帧的描边带透明度，不先清底会逐帧叠浓。
        bitmap.fill(0);

        let ink = Ink::for_background(theme.bg);
        let panel = crate::Color::from_rgba(theme.bg[0], theme.bg[1], theme.bg[2], 255);
        // 圆角取主题里那一份，与候选窗同值，否则抽屉推出时边角对不上。
        let radius = theme.radius * scale;
        bitmap.fill_round_rect(0.0, 0.0, width, height, radius, theme.border);
        bitmap.fill_round_rect(
            1.0,
            1.0,
            width - 2.0,
            height - 2.0,
            (radius - 1.0).max(0.0),
            panel,
        );

        let ascent = self.fonts.ascent();
        let title_baseline = (PAD + ascent) * scale;
        self.fonts.draw(
            bitmap,
            "候选窗外观",
            SIDE_PAD * scale,
            title_baseline,
            ink.text,
        );

        for (index, text) in SWATCH_LABELS.iter().enumerate() {
            let baseline = (self.layout.swatch_labels[index] + ascent) * scale;
            self.fonts
                .draw(bitmap, text, SIDE_PAD * scale, baseline, ink.sub);
        }

        for (index, preset) in PRESETS.iter().enumerate() {
            let color = crate::Color::from_rgba(preset[0], preset[1], preset[2], 255);
            Self::draw_swatch(
                bitmap,
                self.layout.swatches[index],
                color,
                hover == Some(Hit::Swatch(index)) && !dragging,
                *preset == theme.bg,
                &ink,
                scale,
            );
        }

        // 第 0 格跟随面板底色：它画的是当前自动推导结果，随第一排变化，与固定
        // 预设靠颜色本身区分，不再叠标记。
        let auto = theme.auto_accent();
        for (index, preset) in ACCENT_PRESETS.iter().enumerate() {
            let rgb = preset.unwrap_or(auto);
            Self::draw_swatch(
                bitmap,
                self.layout.accents[index],
                crate::Color::from_rgba(rgb[0], rgb[1], rgb[2], 255),
                hover == Some(Hit::AccentSwatch(index)) && !dragging,
                theme.accent_rgb == *preset,
                &ink,
                scale,
            );
        }

        let labels = [
            format!("不透明度 {}%", (theme.opacity * 100.0).round() as i32),
            format!("字号 {} px", theme.font_px.round() as i32),
        ];
        for (index, text) in labels.iter().enumerate() {
            let baseline = (self.layout.labels[index] + ascent) * scale;
            self.fonts
                .draw(bitmap, text, SIDE_PAD * scale, baseline, ink.sub);
        }

        let span = Theme::FONT_MAX - Theme::FONT_MIN;
        let font_fraction = ((theme.font_px - Theme::FONT_MIN) / span).clamp(0.0, 1.0);
        Self::draw_slider(
            bitmap,
            self.layout.tracks[0],
            theme.opacity,
            &ink,
            panel,
            scale,
        );
        Self::draw_slider(
            bitmap,
            self.layout.tracks[1],
            font_fraction,
            &ink,
            panel,
            scale,
        );

        bitmap
    }

    /// 画一格色板：圆角方块，环画在外侧——选中用主色，悬停用浅色，平时一圈细描边；
    /// 选中的那格右下角再压一枚对勾。
    fn draw_swatch(
        bitmap: &mut Bitmap,
        rect: Rect,
        color: u32,
        hovered: bool,
        selected: bool,
        ink: &Ink,
        scale: f32,
    ) {
        let (x, y, w, h) = (
            rect.x * scale,
            rect.y * scale,
            rect.w * scale,
            rect.h * scale,
        );
        let radius = SWATCH_RADIUS * scale;
        let (edge, ring) = match (selected, hovered) {
            (true, _) => (2.0, ink.knob),
            (false, true) => (2.0, ink.hover),
            (false, false) => (1.0, ink.track),
        };
        let edge = edge * scale;
        bitmap.fill_round_rect(
            x - edge,
            y - edge,
            w + edge * 2.0,
            h + edge * 2.0,
            radius + edge,
            ring,
        );
        bitmap.fill_round_rect(x, y, w, h, radius, color);
        if selected {
            Self::draw_badge(bitmap, rect, ink, scale);
        }
    }

    /// 右下角的对勾：实心圆底贴着右下角内侧，两段粗线拼成折。
    fn draw_badge(bitmap: &mut Bitmap, rect: Rect, ink: &Ink, scale: f32) {
        let size = BADGE * scale;
        let radius = size / 2.0;
        let cx = (rect.x + rect.w) * scale - radius;
        let cy = (rect.y + rect.h) * scale - radius;
        bitmap.fill_round_rect(cx - radius, cy - radius, size, size, radius, ink.knob);
        let points = [(-0.28, 0.04), (-0.06, 0.24), (0.30, -0.18)];
        for pair in points.windows(2) {
            let a = (cx + pair[0].0 * size, cy + pair[0].1 * size);
            let b = (cx + pair[1].0 * size, cy + pair[1].1 * size);
            Self::stroke(bitmap, a, b, 1.6 * scale, ink.badge);
        }
    }

    /// 一段粗线：沿法向摊成四边形。
    fn stroke(bitmap: &mut Bitmap, a: (f32, f32), b: (f32, f32), half: f32, color: u32) {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let length = (dx * dx + dy * dy).sqrt();
        if length <= 0.0 {
            return;
        }
        let (nx, ny) = (-dy / length * half, dx / length * half);
        bitmap.fill_quad(
            [
                (a.0 + nx, a.1 + ny),
                (b.0 + nx, b.1 + ny),
                (b.0 - nx, b.1 - ny),
                (a.0 - nx, a.1 - ny),
            ],
            color,
        );
    }

    /// 一条滑杆：胶囊轨道、已填充段、竖条滑块。
    ///
    /// 填充段只在起点端收圆角，靠滑块一侧切平：跟着值移动的圆头会浮在轨道中间，
    /// 看起来像另一颗药丸。滑块为「亮芯 + 一圈底色缝隙」，缝隙兜住上下两端。
    fn draw_slider(
        bitmap: &mut Bitmap,
        track: Rect,
        fraction: f32,
        ink: &Ink,
        gap: u32,
        scale: f32,
    ) {
        let fraction = fraction.clamp(0.0, 1.0);
        let (tx, ty, tw, th) = (
            track.x * scale,
            track.y * scale,
            track.w * scale,
            track.h * scale,
        );
        // 两端各留半个滑块宽，拖到头时滑块仍在轨道内。
        let inset = HANDLE_W * scale / 2.0;
        let span = (tw - inset * 2.0).max(0.0);
        let thumb_x = tx + inset + span * fraction;

        bitmap.fill_round_rect(tx, ty, tw, th, th / 2.0, ink.track);

        let filled = thumb_x - tx;
        if filled > 0.0 {
            let cap = filled.min(th);
            bitmap.fill_round_rect(tx, ty, cap, th, th / 2.0, ink.knob);
            if filled > th / 2.0 {
                bitmap.fill_rect(tx + th / 2.0, ty, filled - th / 2.0, th, ink.knob);
            }
        }

        let handle_w = HANDLE_W * scale;
        let handle_h = HANDLE_H * scale;
        let hx = (thumb_x - handle_w / 2.0).round();
        let hy = (ty + th / 2.0 - handle_h / 2.0).round();
        bitmap.fill_round_rect(hx, hy, handle_w, handle_h, handle_w / 2.0, gap);
        bitmap.fill_round_rect(
            hx + 1.0,
            hy + 1.0,
            (handle_w - 2.0).max(0.0),
            (handle_h - 2.0).max(0.0),
            (handle_w / 2.0 - 1.0).max(0.0),
            ink.knob,
        );
    }
}

/// 按底色亮度反算出来的一组颜色。
struct Ink {
    text: u32,
    sub: u32,
    track: u32,
    hover: u32,
    knob: u32,
    badge: u32,
}

impl Ink {
    fn for_background(bg: [u8; 3]) -> Self {
        let luminance =
            0.2126 * bg[0] as f32 + 0.7152 * bg[1] as f32 + 0.0722 * bg[2] as f32;
        if luminance >= 140.0 {
            Self {
                text: crate::Color::from_rgba(29, 27, 32, 255),
                sub: crate::Color::from_rgba(29, 27, 32, 150),
                track: crate::Color::from_rgba(29, 27, 32, 41),
                hover: crate::Color::from_rgba(29, 27, 32, 26),
                knob: crate::Color::from_rgba(124, 106, 178, 255),
                badge: crate::Color::from_rgba(255, 255, 255, 255),
            }
        } else {
            Self {
                text: crate::Color::from_rgba(240, 238, 244, 255),
                sub: crate::Color::from_rgba(240, 238, 244, 160),
                track: crate::Color::from_rgba(240, 238, 244, 41),
                hover: crate::Color::from_rgba(240, 238, 244, 30),
                knob: crate::Color::from_rgba(200, 188, 232, 255),
                badge: crate::Color::from_rgba(29, 27, 32, 255),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 一排色板撑满两侧留白，各格等宽且间隔一致。
    #[test]
    fn presets_fill_one_row() {
        let layout = Layout::new();
        let first = layout.swatches[0];
        let last = layout.swatches[SWATCH_COLS - 1];
        assert_eq!(first.x, SIDE_PAD);
        assert_eq!(last.x + last.w, WIDTH - SIDE_PAD);
        for pair in layout.swatches.windows(2) {
            assert_eq!(pair[0].w, pair[1].w);
            assert_eq!(pair[1].x - (pair[0].x + pair[0].w), SWATCH_GAP);
        }
    }

    /// 两排色板不重叠，且第二排落在第一排下方。
    #[test]
    fn accent_row_sits_below_panel_row() {
        let layout = Layout::new();
        assert_eq!(layout.swatches.len(), layout.accents.len());
        for (panel, accent) in layout.swatches.iter().zip(layout.accents.iter()) {
            assert_eq!(panel.x, accent.x, "两排色板对齐");
            assert!(accent.y >= panel.y + SWATCH_H, "两排色板不该重叠");
        }
    }

    /// 预设之间要有足够色差，一排看过去不能像重复的。
    #[test]
    fn accent_presets_are_distinct() {
        let mut seen: Vec<[u8; 3]> = Vec::new();
        for preset in ACCENT_PRESETS.iter().flatten() {
            for other in &seen {
                let distance: i32 = (0..3)
                    .map(|channel| (preset[channel] as i32 - other[channel] as i32).abs())
                    .sum();
                assert!(distance > 40, "{preset:?} 与 {other:?} 太接近");
            }
            seen.push(*preset);
        }
    }

    #[test]
    fn hit_test_covers_swatches_and_sliders() {
        let settings = Settings::new().expect("加载系统字体");
        let layout = &settings.layout;
        for (index, rect) in layout.swatches.iter().enumerate() {
            assert_eq!(
                settings.hit(rect.x + 1.0, rect.y + 1.0, 1.0),
                Some(Hit::Swatch(index))
            );
        }
        for (index, rect) in layout.accents.iter().enumerate() {
            assert_eq!(
                settings.hit(rect.x + 1.0, rect.y + 1.0, 1.0),
                Some(Hit::AccentSwatch(index))
            );
        }
        assert_eq!(
            settings.hit(layout.tracks[0].x + 2.0, layout.tracks[0].y, 1.0),
            Some(Hit::Opacity)
        );
        assert_eq!(
            settings.hit(layout.tracks[1].x + 2.0, layout.tracks[1].y, 1.0),
            Some(Hit::Font)
        );
        assert_eq!(
            settings.hit(WIDTH - 2.0, 2.0, 1.0),
            None,
            "边角不该命中"
        );
    }

    #[test]
    fn slider_maps_position_to_opacity() {
        let settings = Settings::new().expect("加载系统字体");
        let track = settings.layout.tracks[0];
        assert_eq!(settings.opacity_at(track.x, 1.0), 0.0);
        assert_eq!(settings.opacity_at(track.x + track.w, 1.0), 1.0);
        assert!((settings.opacity_at(track.x + track.w / 2.0, 1.0) - 0.5).abs() < 0.02);
        // 越界夹住。
        assert_eq!(settings.opacity_at(track.x - 50.0, 1.0), 0.0);
        assert_eq!(settings.opacity_at(track.x + track.w + 50.0, 1.0), 1.0);
    }

    /// 字号滑杆两端即上下限，中间取整。
    #[test]
    fn font_slider_maps_to_pixel_range() {
        let settings = Settings::new().expect("加载系统字体");
        let track = settings.layout.tracks[1];
        assert_eq!(settings.font_at(track.x, 1.0), Theme::FONT_MIN);
        assert_eq!(settings.font_at(track.x + track.w, 1.0), Theme::FONT_MAX);
        let middle = settings.font_at(track.x + track.w / 2.0, 1.0);
        assert!(
            (Theme::FONT_MIN..=Theme::FONT_MAX).contains(&middle),
            "中间值 {middle} 越界"
        );
        assert_eq!(middle.fract(), 0.0, "字号应当取整");
        // 拖出面板也夹在上下限内。
        assert_eq!(settings.font_at(track.x - 50.0, 1.0), Theme::FONT_MIN);
        assert_eq!(settings.font_at(track.x + track.w + 50.0, 1.0), Theme::FONT_MAX);
    }

    #[test]
    fn render_matches_size() {
        let mut settings = Settings::new().expect("加载系统字体");
        let theme = Theme::default();
        let (w, h) = settings.size(1.0);
        let bitmap = settings.render(&theme, None, false, 1.0);
        assert_eq!((bitmap.width, bitmap.height), (w, h));
    }
}
