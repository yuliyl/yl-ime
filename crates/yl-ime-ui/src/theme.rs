//! 候选窗的配色与尺寸。
//!
//! 面板底色拆成「RGB + 不透明度」两份可调参数；文字、序号、边框等颜色不写死，
//! 由 [`Theme::refresh`] 按底色亮度重算。
//!
//! 选中块底色可由 [`Theme::accent_rgb`] 单独指定，缺省随底色亮度推导；选中块上的
//! 文字颜色始终按选中块亮度反算，保证对比度。

use crate::Color;

#[derive(Clone)]
pub struct Theme {
    pub font_px: f32,
    pub padding: f32,
    pub cell_padding: f32,
    pub gap: f32,
    pub badge_gap: f32,
    pub radius: f32,
    /// 面板底色（预乘 ARGB），由 [`bg`](Self::bg) 与 [`opacity`](Self::opacity) 合成。
    pub panel: u32,
    /// 面板描边。
    pub border: u32,
    /// 组字串颜色。
    pub preedit: u32,
    /// 普通候选文字颜色。
    pub text: u32,
    /// 选中块底色。
    pub accent: u32,
    /// 选中块上的文字与序号颜色。
    pub accent_text: u32,
    /// 候选序号颜色。
    pub index: u32,
    /// 候选窗最前面那条强调竖线。
    pub stripe: u32,
    /// 面板底色的 RGB 分量，不含不透明度。
    pub bg: [u8; 3],
    /// 面板底色的不透明度，`0.0..=1.0`。
    pub opacity: f32,
    /// 用户指定的选中块底色；`None` 表示按面板底色自动推导。
    pub accent_rgb: Option<[u8; 3]>,
}

impl Default for Theme {
    fn default() -> Self {
        let mut theme = Self {
            font_px: Self::FONT_DEFAULT,
            padding: 10.0,
            cell_padding: 8.0,
            gap: 2.0,
            badge_gap: 4.0,
            radius: 14.0,
            // 这几个颜色由 `refresh` 按底色亮度统一重算，这里先占位。
            panel: 0,
            border: 0,
            preedit: 0,
            text: 0,
            accent: 0,
            accent_text: 0,
            index: 0,
            stripe: 0,
            bg: [28, 27, 32],
            opacity: 1.0,
            accent_rgb: None,
        };
        theme.refresh();
        theme
    }
}

impl Theme {
    /// 字号可调范围（像素），滑杆与配置读取共用。
    pub const FONT_MIN: f32 = 14.0;
    pub const FONT_MAX: f32 = 40.0;
    /// 默认字号，也是配置缺失或写坏时的兜底。
    pub const FONT_DEFAULT: f32 = 24.0;

    /// 换字号。取整到整数像素并夹在 [`FONT_MIN`](Self::FONT_MIN) 与
    /// [`FONT_MAX`](Self::FONT_MAX) 之间，写坏的配置也不会把字画成不可见。
    pub fn set_font_px(&mut self, px: f32) {
        let px = if px.is_finite() { px } else { Self::FONT_DEFAULT };
        self.font_px = px.round().clamp(Self::FONT_MIN, Self::FONT_MAX);
    }

    /// 换面板底色（RGB），不透明度不变。
    pub fn set_background(&mut self, bg: [u8; 3]) {
        self.bg = bg;
        self.refresh();
    }

    /// 换面板不透明度，`0.0..=1.0`，越界夹住。非有限值（TOML 里写着 `nan`）
    /// 会画成全透明，退回 `1.0`。
    pub fn set_opacity(&mut self, opacity: f32) {
        self.opacity = if opacity.is_finite() {
            opacity.clamp(0.0, 1.0)
        } else {
            1.0
        };
        self.refresh();
    }

    /// 指定选中块底色；`None` 恢复为按面板底色自动推导。
    pub fn set_accent(&mut self, accent: Option<[u8; 3]>) {
        self.accent_rgb = accent;
        self.refresh();
    }

    /// 自动推导出的选中块底色，设置浮层用它画「跟随」色板。
    pub fn auto_accent(&self) -> [u8; 3] {
        auto_accent(self.bg)
    }

    /// 用当前 `bg` 与 `opacity` 合成预乘 ARGB 的 `panel`，并按亮度重算文字、
    /// 序号、选中块等颜色。
    pub fn refresh(&mut self) {
        self.panel = Color::from_rgba(
            self.bg[0],
            self.bg[1],
            self.bg[2],
            opacity_u8(self.opacity),
        );
        if luminance(self.bg) >= 140.0 {
            self.border = Color::from_rgba(121, 116, 126, 46);
            self.preedit = Color::from_rgba(73, 69, 79, 255);
            self.text = Color::from_rgba(29, 27, 32, 255);
            self.index = Color::from_rgba(121, 116, 126, 255);
            self.stripe = Color::from_rgba(124, 106, 178, 255);
        } else {
            self.border = Color::from_rgba(232, 226, 240, 46);
            self.preedit = Color::from_rgba(200, 196, 208, 255);
            self.text = Color::from_rgba(255, 255, 255, 255);
            self.index = Color::from_rgba(186, 182, 196, 255);
            self.stripe = Color::from_rgba(200, 188, 232, 255);
        }
        let accent = self.accent_rgb.unwrap_or_else(|| auto_accent(self.bg));
        let accent_text = text_on(accent);
        self.accent = Color::from_rgba(accent[0], accent[1], accent[2], 255);
        self.accent_text = Color::from_rgba(accent_text[0], accent_text[1], accent_text[2], 255);
    }
}

/// 感知亮度，取值 `0..=255`。
fn luminance(rgb: [u8; 3]) -> f32 {
    0.2126 * rgb[0] as f32 + 0.7152 * rgb[1] as f32 + 0.0722 * rgb[2] as f32
}

/// 未指定时的选中块底色：浅底用淡紫，深底用深紫。
fn auto_accent(bg: [u8; 3]) -> [u8; 3] {
    if luminance(bg) >= 140.0 {
        [232, 222, 248]
    } else {
        [79, 55, 139]
    }
}

/// 选中块上的文字颜色：按选中块亮度取深字或白字。
fn text_on(rgb: [u8; 3]) -> [u8; 3] {
    if luminance(rgb) >= 140.0 {
        [29, 25, 43]
    } else {
        [255, 255, 255]
    }
}

/// `0.0..=1.0` 的不透明度换算成 `0..=255` 的 alpha 字节。
fn opacity_u8(opacity: f32) -> u8 {
    (opacity.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// 落盘用的配置：只存用户改过的项，其余走默认值。
///
/// 单独成结构体而非给 `Theme` 挂 serde，磁盘格式才能只增不改，老配置文件仍可读。
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ThemeFile {
    /// 面板底色，`#rrggbb`。
    pub background: String,
    /// 面板不透明度，`0.0..=1.0`。
    pub opacity: f32,
    /// 候选窗字号（像素），缺省用 [`Theme::FONT_DEFAULT`]。
    pub font_px: f32,
    /// 选中块底色，`#rrggbb`；空串表示跟随面板底色。
    pub accent: String,
}

impl ThemeFile {
    pub fn from_theme(theme: &Theme) -> Self {
        Self {
            background: to_hex(theme.bg),
            opacity: theme.opacity,
            font_px: theme.font_px,
            accent: theme.accent_rgb.map(to_hex).unwrap_or_default(),
        }
    }

    /// 套到主题上。写坏的颜色字符串只跳过那一项，不让整份配置失效。
    pub fn apply(&self, theme: &mut Theme) {
        if let Some(bg) = parse_hex(&self.background) {
            theme.set_background(bg);
        }
        theme.set_opacity(self.opacity);
        theme.set_font_px(self.font_px);
        theme.set_accent(parse_hex(&self.accent));
    }

    pub fn to_toml(&self) -> String {
        let mut out = String::new();
        out.push_str("background = \"");
        out.push_str(&self.background);
        out.push_str("\"\nopacity = ");
        out.push_str(&format!("{:.2}", self.opacity.clamp(0.0, 1.0)));
        out.push('\n');
        out.push_str(&format!("font_px = {:.1}\n", self.font_px));
        out.push_str("accent = \"");
        out.push_str(&self.accent);
        out.push_str("\"\n");
        out
    }

    /// 读配置文件。缺项按默认值补，多余项忽略。
    pub fn from_toml(text: &str) -> Self {
        let background = field(text, "background")
            .map(|value| value.to_owned())
            .unwrap_or_else(|| to_hex(Theme::default().bg));
        let opacity = field(text, "opacity")
            .and_then(|value| value.parse::<f32>().ok())
            .unwrap_or(1.0);
        let font_px = field(text, "font_px")
            .and_then(|value| value.parse::<f32>().ok())
            .unwrap_or(Theme::FONT_DEFAULT);
        let accent = field(text, "accent")
            .map(|value| value.to_owned())
            .unwrap_or_default();
        Self {
            background,
            opacity,
            font_px,
            accent,
        }
    }
}

/// 取 TOML 顶层键的值，去掉引号与行尾注释。
///
/// 只认 `key = value`：文件由本程序写出，手改也只会动这几个键，不值得引入完整解析器。
fn field<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('#') {
            continue;
        }
        let Some(rest) = line.strip_prefix(key) else {
            continue;
        };
        let Some(rest) = rest.trim_start().strip_prefix('=') else {
            continue;
        };
        let mut value = rest.trim();
        if let Some(end) = value.find(" #") {
            value = value[..end].trim_end();
        }
        if value.len() >= 2 && value.starts_with('"') && value.ends_with('"') {
            value = &value[1..value.len() - 1];
        }
        return Some(value);
    }
    None
}

fn to_hex(bg: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", bg[0], bg[1], bg[2])
}

/// `#rrggbb` 或 `rrggbb`，大小写均可。
fn parse_hex(text: &str) -> Option<[u8; 3]> {
    let text = text.trim().trim_start_matches('#');
    if text.len() != 6 || !text.is_ascii() {
        return None;
    }
    let mut out = [0u8; 3];
    for (index, slot) in out.iter_mut().enumerate() {
        *slot = u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).ok()?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_panel_matches_bg_and_opacity() {
        let theme = Theme::default();
        assert_eq!(theme.bg, [28, 27, 32]);
        assert_eq!(theme.opacity, 1.0);
        assert_eq!(theme.panel, Color::from_rgba(28, 27, 32, 255));
        assert_eq!(theme.font_px, 24.0);
    }

    #[test]
    fn ink_follows_background_luminance() {
        let dark = Theme::default();
        assert_eq!(dark.text, Color::from_rgba(255, 255, 255, 255), "深底该用白字");
        let mut light = Theme::default();
        light.set_background([243, 237, 247]);
        assert_eq!(light.text, Color::from_rgba(29, 27, 32, 255), "浅底该用深字");
    }

    #[test]
    fn set_background_rebuilds_panel() {
        let mut theme = Theme::default();
        theme.set_background([0, 0, 0]);
        assert_eq!(theme.panel, Color::from_rgba(0, 0, 0, 255));
        assert_eq!(theme.bg, [0, 0, 0]);
    }

    #[test]
    fn opacity_is_clamped_and_baked_into_alpha() {
        let mut theme = Theme::default();
        theme.set_opacity(0.5);
        assert_eq!(theme.opacity, 0.5);
        assert_eq!(theme.panel, Color::from_rgba(28, 27, 32, 128));
        theme.set_opacity(2.0);
        assert_eq!(theme.opacity, 1.0);
        theme.set_opacity(f32::NAN);
        assert_eq!(theme.opacity, 1.0, "NaN 不该把面板画成透明");
    }

    #[test]
    fn hex_round_trip() {
        assert_eq!(parse_hex("#1d1b20"), Some([29, 27, 32]));
        assert_eq!(parse_hex("1D1B20"), Some([29, 27, 32]));
        assert_eq!(parse_hex("#12345"), None);
        assert_eq!(parse_hex("#gggggg"), None);
        assert_eq!(to_hex([29, 27, 32]), "#1d1b20");
    }

    #[test]
    fn theme_file_round_trip() {
        let mut theme = Theme::default();
        theme.set_background([30, 41, 59]);
        theme.set_opacity(0.62);
        let file = ThemeFile::from_theme(&theme);
        let text = file.to_toml();
        let back = ThemeFile::from_toml(&text);
        assert_eq!(back, file);
        let mut applied = Theme::default();
        back.apply(&mut applied);
        assert_eq!(applied.bg, [30, 41, 59]);
        assert_eq!(applied.opacity, 0.62);
        assert_eq!(applied.panel, Color::from_rgba(30, 41, 59, 158));
        assert_eq!(applied.accent_rgb, None);
    }

    #[test]
    fn accent_override_keeps_contrast() {
        let mut theme = Theme::default();
        theme.set_accent(Some([255, 214, 0]));
        assert_eq!(theme.accent, Color::from_rgba(255, 214, 0, 255));
        assert_eq!(theme.accent_text, Color::from_rgba(29, 25, 43, 255), "亮底配深字");
        theme.set_accent(Some([20, 30, 60]));
        assert_eq!(theme.accent_text, Color::from_rgba(255, 255, 255, 255), "暗底配白字");
        theme.set_accent(None);
        assert_eq!(theme.accent, Color::from_rgba(79, 55, 139, 255), "深底自动取深紫");
    }

    #[test]
    fn accent_survives_theme_file() {
        let mut theme = Theme::default();
        theme.set_accent(Some([56, 122, 201]));
        let text = ThemeFile::from_theme(&theme).to_toml();
        assert!(text.contains("accent = \"#387ac9\""), "{text}");
        let mut applied = Theme::default();
        ThemeFile::from_toml(&text).apply(&mut applied);
        assert_eq!(applied.accent_rgb, Some([56, 122, 201]));
        assert_eq!(applied.accent, Color::from_rgba(56, 122, 201, 255));
    }

    #[test]
    fn theme_file_tolerates_hand_edits() {
        let text = "# 我手改的\nbackground = \"#FFFFFF\" # 白底\nopacity = 0.4\n";
        let file = ThemeFile::from_toml(text);
        assert_eq!(file.background, "#FFFFFF");
        assert_eq!(file.opacity, 0.4);
        let broken = ThemeFile::from_toml("background = \"不是颜色\"\nopacity = 7\n");
        let mut theme = Theme::default();
        broken.apply(&mut theme);
        assert_eq!(theme.bg, [28, 27, 32], "坏颜色应退回默认");
        assert_eq!(theme.opacity, 1.0, "越界透明度应夹住");
    }
}
