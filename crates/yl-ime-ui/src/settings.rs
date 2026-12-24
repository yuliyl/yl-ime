//! 候选窗外观设置浮层。
//!
//! 三样可调：面板底色、不透明度、字号。底色给一排色板，点一下就换；
//! 不透明度与字号各给一条滑杆，按住拖动实时生效。
//!
//! 浮层本身就用当前底色画，所以调的时候看到的就是候选窗未来的样子，
//! 不需要额外的预览区域。文字与轨道颜色按底色亮度自动反色，
//! 换成深色底也读得清。

use crate::canvas::Bitmap;
use crate::font::{FontError, Fonts};
use crate::theme::Theme;

/// 可选的底色。顺序从浅到深，排成一行正好铺满面板。
pub const PRESETS: [[u8; 3]; 6] = [
    [243, 237, 247],
    [250, 250, 250],
    [232, 234, 237],
    [43, 45, 49],
    [24, 26, 32],
    [30, 41, 59],
];

const WIDTH: f32 = 232.0;
const PAD: f32 = 14.0;
const SIDE_PAD: f32 = 18.0;
const TITLE_H: f32 = 18.0;
const GAP_TITLE: f32 = 10.0;
const SWATCH: f32 = 26.0;
const SWATCH_GAP: f32 = 8.0;
const GAP_SWATCH: f32 = 14.0;
const LABEL_H: f32 = 16.0;
const GAP_LABEL: f32 = 6.0;
const SLIDER_H: f32 = 32.0;
const TRACK_H: f32 = 16.0;
const HANDLE_W: f32 = 4.0;
const HANDLE_H: f32 = 28.0;
const GAP_SLIDER: f32 = 14.0;
/// 滑杆条数：不透明度与字号各一条。
const SLIDERS: usize = 2;
const FONT_PX: f32 = 13.0;

/// 指针落在浮层的哪一块。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Swatch(usize),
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
    swatches: [Rect; PRESETS.len()],
    /// 两条滑杆：0 是不透明度，1 是字号。
    tracks: [Rect; SLIDERS],
    /// 两条滑杆各自标签行的顶边。
    labels: [f32; SLIDERS],
    height: f32,
}

impl Layout {
    fn new() -> Self {
        let mut y = PAD + TITLE_H + GAP_TITLE;
        let total =
            PRESETS.len() as f32 * SWATCH + (PRESETS.len() as f32 - 1.0) * SWATCH_GAP;
        let left = (WIDTH - total) / 2.0;
        let swatches = std::array::from_fn(|index| Rect {
            x: left + index as f32 * (SWATCH + SWATCH_GAP),
            y,
            w: SWATCH,
            h: SWATCH,
        });
        y += SWATCH + GAP_SWATCH;

        // 两条滑杆上下排：先不透明度，再字号。标签压在自己那条滑杆上方。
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
            tracks,
            labels,
            height,
        }
    }
}

pub struct Settings {
    fonts: Fonts,
    layout: Layout,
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
        })
    }

    /// 浮层像素尺寸。尺寸固定，改内容只需改上面那组常量。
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
        // 滑杆的可点区域比轨道本身高：轨道才 6 像素，不好点。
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

    /// 字号滑杆上的横坐标换算成字号（像素），取整到整数。
    pub fn font_at(&self, x: f32, scale: f32) -> f32 {
        let fraction = self.fraction(self.layout.tracks[1], x, scale);
        let span = Theme::FONT_MAX - Theme::FONT_MIN;
        (Theme::FONT_MIN + span * fraction).round()
    }

    /// 横坐标落在轨道上的比例，越界夹住。
    fn fraction(&self, track: Rect, x: f32, scale: f32) -> f32 {
        let scale = scale.max(1.0);
        ((x / scale - track.x) / track.w).clamp(0.0, 1.0)
    }

    /// 画一帧浮层。`theme` 提供底色与不透明度，其余颜色按底色亮度反算。
    pub fn render(
        &mut self,
        theme: &Theme,
        hover: Option<Hit>,
        dragging: bool,
        scale: f32,
    ) -> Bitmap {
        let scale = scale.max(1.0);
        self.fonts.set_px(FONT_PX * scale);
        let width = WIDTH * scale;
        let height = self.layout.height * scale;
        let mut bitmap = Bitmap::new(width.round() as u32, height.round() as u32);

        let ink = Ink::for_background(theme.bg);
        // 圆角跟候选窗共用主题里那一份：两块面板的底必须一模一样，
        // 否则抽屉推出来时能看出两张皮的边角对不上。
        let radius = theme.radius * scale;
        bitmap.fill_round_rect(0.0, 0.0, width, height, radius, theme.border);
        bitmap.fill_round_rect(
            1.0,
            1.0,
            width - 2.0,
            height - 2.0,
            (radius - 1.0).max(0.0),
            theme.panel,
        );

        let ascent = self.fonts.ascent();
        let title_baseline = (PAD + ascent) * scale;
        self.fonts.draw(
            &mut bitmap,
            "候选窗外观",
            SIDE_PAD * scale,
            title_baseline,
            ink.text,
        );

        for (index, preset) in PRESETS.iter().enumerate() {
            let rect = self.layout.swatches[index];
            let color = crate::Color::from_rgba(preset[0], preset[1], preset[2], 255);
            let (x, y, size) = (rect.x * scale, rect.y * scale, rect.w * scale);
            if hover == Some(Hit::Swatch(index)) && !dragging {
                bitmap.fill_round_rect(
                    x - 2.0 * scale,
                    y - 2.0 * scale,
                    size + 4.0 * scale,
                    size + 4.0 * scale,
                    (size + 4.0 * scale) / 2.0,
                    ink.hover,
                );
            }
            bitmap.fill_round_rect(x, y, size, size, size / 2.0, color);
            if *preset == theme.bg {
                // 选中的色板描一圈：浅底用深环、深底用浅环，都看得见。
                bitmap.fill_round_rect(
                    x - scale,
                    y - scale,
                    size + 2.0 * scale,
                    size + 2.0 * scale,
                    (size + 2.0 * scale) / 2.0,
                    ink.text,
                );
                bitmap.fill_round_rect(
                    x + 1.5 * scale,
                    y + 1.5 * scale,
                    size - 3.0 * scale,
                    size - 3.0 * scale,
                    (size - 3.0 * scale) / 2.0,
                    color,
                );
            }
        }

        let labels = [
            format!("不透明度 {}%", (theme.opacity * 100.0).round() as i32),
            format!("字号 {} px", theme.font_px.round() as i32),
        ];
        for (index, text) in labels.iter().enumerate() {
            let baseline = (self.layout.labels[index] + ascent) * scale;
            self.fonts
                .draw(&mut bitmap, text, SIDE_PAD * scale, baseline, ink.sub);
        }

        let span = Theme::FONT_MAX - Theme::FONT_MIN;
        let font_fraction = ((theme.font_px - Theme::FONT_MIN) / span).clamp(0.0, 1.0);
        Self::draw_slider(
            &mut bitmap,
            self.layout.tracks[0],
            theme.opacity,
            &ink,
            theme.panel,
            scale,
        );
        Self::draw_slider(
            &mut bitmap,
            self.layout.tracks[1],
            font_fraction,
            &ink,
            theme.panel,
            scale,
        );

        bitmap
    }

    /// 一条滑杆：胶囊轨道、已填充的部分、竖条滑块。两条滑杆只是取值来源不同。
    ///
    /// 造型与 yl-niri 的滑杆一致：16px 厚胶囊轨道配一根比轨道更高、更窄的
    /// 竖条滑块。轨道先整条铺底再叠填充段，滑块不把轨道切成两截；填充段只在
    /// 起点那端收圆角，靠滑块的一侧切平——跟着值一起跑的圆头会一直浮在轨道
    /// 中间，看着像另一颗药丸叠上来。滑块画成「亮芯 + 一圈底色缝隙」的胶囊，
    /// 缝隙顺着圆角兜住上下两端，整条读作「亮条 + 一圈底边」。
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
        // 滑块中心在两端各留半个滑块宽，拖到头时滑块整根仍在轨道里。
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
            }
        } else {
            Self {
                text: crate::Color::from_rgba(240, 238, 244, 255),
                sub: crate::Color::from_rgba(240, 238, 244, 160),
                track: crate::Color::from_rgba(240, 238, 244, 41),
                hover: crate::Color::from_rgba(240, 238, 244, 30),
                knob: crate::Color::from_rgba(200, 188, 232, 255),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_fit_on_one_row() {
        let total =
            PRESETS.len() as f32 * SWATCH + (PRESETS.len() as f32 - 1.0) * SWATCH_GAP;
        assert!(
            total + SIDE_PAD * 2.0 <= WIDTH + 0.01,
            "色板一行放不下"
        );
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
        // 越界夹住，别让拖出面板时把值拖飞。
        assert_eq!(settings.opacity_at(track.x - 50.0, 1.0), 0.0);
        assert_eq!(settings.opacity_at(track.x + track.w + 50.0, 1.0), 1.0);
    }

    /// 字号滑杆两端就是可调上下限，中间落在区间内且取整。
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
        // 拖出面板也夹在上下限里。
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
