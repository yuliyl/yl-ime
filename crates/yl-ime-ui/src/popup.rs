//! 候选窗排版与绘制。
//!
//! 布局为「│1.候选 2.候选 … │ ◀ ▶」：左端一条强调竖线贴边撑满，尾部一条
//! 细分隔线加一对实心箭头，到头的方向灰掉；选中的候选刷成强调色圆角块。
//!
//! 组字串不画在候选窗里，经 `set_preedit_string` 交给应用画在光标处的文本流中。
//! 宽度随内容伸缩：一页排几个候选、词有多长，窗就多宽。

use std::path::Path;

use crate::canvas::{Bitmap, Color};
use crate::font::{FontError, Fonts};
use crate::theme::Theme;

/// 翻页箭头的灰态依据：当前页号与总页数。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pages {
    /// 当前页号，从 0 开始。
    pub index: usize,
    /// 总页数，至少 1。
    pub count: usize,
}

impl Pages {
    /// 只有一页：两个箭头都灰掉。
    pub const ONE: Self = Self { index: 0, count: 1 };

    /// 还有上一页吗。
    pub fn has_prev(&self) -> bool {
        self.index > 0
    }

    /// 还有下一页吗。
    pub fn has_next(&self) -> bool {
        self.index + 1 < self.count
    }
}

/// 左侧强调条的宽度。
const STRIPE_W: f32 = 4.0;
/// 强调条与第一个候选之间的间距。
const STRIPE_GAP: f32 = 10.0;
/// 候选、分隔线、箭头三者之间的间距。
const TAIL_GAP: f32 = 7.0;
/// 单个箭头的宽与高。
const ARROW_W: f32 = 8.0;
const ARROW_H: f32 = 11.0;
/// 两个箭头之间的间距。
const ARROW_GAP: f32 = 9.0;

pub struct Popup {
    theme: Theme,
    fonts: Fonts,
}

impl Popup {
    pub fn new(theme: Theme) -> Result<Self, FontError> {
        Self::with_font(theme, None)
    }

    pub fn with_font(theme: Theme, path: Option<&Path>) -> Result<Self, FontError> {
        let fonts = Fonts::load(path, theme.font_px)?;
        Ok(Self { theme, fonts })
    }

    pub fn theme(&self) -> &Theme {
        &self.theme
    }

    /// 换一套主题。字号变化需要同步字体尺寸，这里一并处理。
    pub fn set_theme(&mut self, theme: Theme) {
        self.fonts.set_px(theme.font_px);
        self.theme = theme;
    }

    /// 渲染候选窗；没有候选时返回 `None`，前端据此隐藏候选窗。
    pub fn render(
        &mut self,
        candidates: &[&str],
        selected: Option<usize>,
        pages: Pages,
        scale: f32,
    ) -> Option<Bitmap> {
        if candidates.is_empty() {
            return None;
        }
        let scale = scale.max(1.0);
        let theme = &self.theme;
        self.fonts.set_px(theme.font_px * scale);

        let pad = theme.padding * scale;
        let cell_pad = theme.cell_padding * scale;
        let gap = theme.gap * scale;
        let badge_gap = theme.badge_gap * scale;
        let line_height = self.fonts.line_height();
        let ascent = self.fonts.ascent();

        let stripe = STRIPE_W * scale;
        let stripe_gap = STRIPE_GAP * scale;
        let tail_gap = TAIL_GAP * scale;
        let arrow_w = ARROW_W * scale;
        let arrow_h = ARROW_H * scale;
        let arrow_gap = ARROW_GAP * scale;
        // 分隔线就是一个逻辑像素宽。
        let sep = scale;

        let mut cells = Vec::with_capacity(candidates.len());
        for (index, word) in candidates.iter().enumerate() {
            let badge = badge_text(index);
            let badge_width = match &badge {
                Some(text) => self.fonts.measure(text) + badge_gap,
                None => 0.0,
            };
            let word_width = self.fonts.measure(word);
            cells.push(Cell {
                badge,
                badge_width,
                word: (*word).to_owned(),
                width: cell_pad * 2.0 + badge_width + word_width,
            });
        }

        // 尾部这一截是固定占位，与候选多少无关：候选后的间距、分隔线、一对箭头。
        let tail = gap + tail_gap + sep + tail_gap + arrow_w * 2.0 + arrow_gap;
        // 竖线贴边，候选从它右侧的间距之后开始排。
        let lead = stripe + stripe_gap;

        // 宽度随内容：一页排几个候选、词有多长，窗就多宽，不截断也不设上限。
        let mut width = lead + tail + pad;
        for (index, cell) in cells.iter().enumerate() {
            width += cell.width + if index == 0 { 0.0 } else { gap };
        }
        let width = width.ceil();
        let height = (line_height + pad * 2.0).ceil();

        let mut bitmap = Bitmap::new(width as u32, height as u32);
        let radius = theme.radius * scale;
        // 描边与强调条属于面板本身，随不透明度一起淡出，归零时窗里只剩文字。
        let border = Color::scale(theme.border, theme.opacity);
        let inner_radius = (radius - 1.0).max(0.0);
        bitmap.fill_round_rect(0.0, 0.0, width, height, radius, border);
        // 描边铺的是整块实心，抠掉内圈才只剩一圈；否则半透明面板会被它染灰。
        bitmap.clear_round_rect(1.0, 1.0, width - 2.0, height - 2.0, inner_radius);
        bitmap.fill_round_rect(1.0, 1.0, width - 2.0, height - 2.0, inner_radius, theme.panel);

        // 竖线贴左边框撑满，圆角处按面板圆角裁切，否则会戳出面板。
        bitmap.fill_left_stripe(stripe, radius, Color::scale(theme.stripe, theme.opacity));

        let baseline = pad + ascent;
        let mut x = lead;
        for (index, cell) in cells.iter().enumerate() {
            let selected_here = selected == Some(index);
            if selected_here {
                bitmap.fill_round_rect(x, pad, cell.width, line_height, radius * 0.6, theme.accent);
            }
            let text_color = if selected_here {
                theme.accent_text
            } else {
                theme.text
            };
            let badge_color = if selected_here {
                theme.accent_text
            } else {
                theme.index
            };
            let mut pen = x + cell_pad;
            if let Some(badge) = &cell.badge {
                self.fonts.draw(&mut bitmap, badge, pen, baseline, badge_color);
                pen += cell.badge_width;
            }
            self.fonts
                .draw(&mut bitmap, &cell.word, pen, baseline, text_color);
            x += cell.width + gap;
        }

        // 候选后面一条细分隔线，再跟一对实心三角箭头。
        let sep_x = x + tail_gap;
        let sep_h = line_height * 0.8;
        bitmap.fill_rect(
            sep_x,
            pad + (line_height - sep_h) / 2.0,
            sep,
            sep_h,
            theme.index,
        );

        let arrow_x = sep_x + sep + tail_gap;
        let center_y = pad + line_height / 2.0;
        // 到头的方向灰掉：第一页没有上一页，最后一页没有下一页。
        let dim = Color::scale(theme.text, 0.35);
        let prev_color = if pages.has_prev() { theme.text } else { dim };
        let next_color = if pages.has_next() { theme.text } else { dim };
        bitmap.fill_triangle(
            (arrow_x + arrow_w, center_y - arrow_h / 2.0),
            (arrow_x + arrow_w, center_y + arrow_h / 2.0),
            (arrow_x, center_y),
            prev_color,
        );
        let next_x = arrow_x + arrow_w + arrow_gap;
        bitmap.fill_triangle(
            (next_x, center_y - arrow_h / 2.0),
            (next_x, center_y + arrow_h / 2.0),
            (next_x + arrow_w, center_y),
            next_color,
        );

        Some(bitmap)
    }
}

struct Cell {
    badge: Option<String>,
    badge_width: f32,
    word: String,
    width: f32,
}

fn badge_text(index: usize) -> Option<String> {
    (index < 9).then(|| char::from(b'1' + index as u8).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 序号是 1..=9 的字符，不是 keycode 的十进制写法。
    #[test]
    fn badges_count_from_one() {
        assert_eq!(badge_text(0).as_deref(), Some("1"));
        assert_eq!(badge_text(6).as_deref(), Some("7"));
        assert_eq!(badge_text(8).as_deref(), Some("9"));
        assert_eq!(badge_text(9), None);
    }

    #[test]
    fn no_candidates_hides_popup() {
        let mut popup = Popup::new(Theme::default()).expect("加载系统字体");
        assert!(popup.render(&[], None, Pages::ONE, 1.0).is_none());
    }

    /// 窗宽随内容伸缩：长候选不截断，也不设上限。
    #[test]
    fn width_follows_content_without_cap() {
        let mut popup = Popup::new(Theme::default()).expect("加载系统字体");
        let one = popup
            .render(&["这"], Some(0), Pages::ONE, 1.0)
            .expect("有候选应出图");
        let seven = ["这是一个", "这是一个人", "这是", "这时", "正是", "这里", "这样吧"];
        let page = popup
            .render(&seven, Some(0), Pages::ONE, 1.0)
            .expect("有候选应出图");
        assert!(one.width < page.width, "候选变多时宽度应变大");
        assert!(
            page.width > 460,
            "七个长候选应当宽于旧的 460 上限，实际 {}",
            page.width
        );
        assert_eq!(one.height, page.height, "高度不应随候选数量变化");
    }

    /// 箭头灰态只看页号。
    #[test]
    fn pages_gate_arrows() {
        assert!(!Pages::ONE.has_prev(), "只有一页时两个箭头都灰");
        assert!(!Pages::ONE.has_next());
        let middle = Pages { index: 1, count: 3 };
        assert!(middle.has_prev() && middle.has_next());
        let first = Pages { index: 0, count: 3 };
        assert!(!first.has_prev(), "第一页左箭头灰");
        assert!(first.has_next());
        let last = Pages { index: 2, count: 3 };
        assert!(last.has_prev());
        assert!(!last.has_next(), "最后一页右箭头灰");
    }

    /// 箭头与竖线都落在宽度内。
    #[test]
    fn tail_controls_fit_in_width() {
        let mut popup = Popup::new(Theme::default()).expect("加载系统字体");
        let one = popup
            .render(&["这"], Some(0), Pages { index: 0, count: 5 }, 1.0)
            .expect("有候选应出图");
        let theme = Theme::default();
        let content = 2.0 * theme.padding + STRIPE_W + STRIPE_GAP + 2.0 * theme.cell_padding;
        assert!(
            one.width as f32 > content + ARROW_W * 2.0,
            "宽度 {} 容不下箭头",
            one.width
        );
    }

    /// 不透明度只淡出面板本身，文字照旧；归零时面板完全透明，不留灰底。
    #[test]
    fn opacity_fades_panel_without_grey_wash() {
        let mut theme = Theme::default();
        let mut popup = Popup::new(theme.clone()).expect("加载系统字体");
        let words = ["这", "是"];
        let opaque = popup
            .render(&words, Some(0), Pages::ONE, 1.0)
            .expect("有候选应出图");
        let (px, py) = (opaque.width as usize - 4, opaque.height as usize / 2);
        let probe = py * opaque.width as usize + px;
        assert_eq!(opaque.pixels[probe], theme.panel, "不透明时面板应是原色");

        theme.set_opacity(0.5);
        popup.set_theme(theme.clone());
        let half = popup
            .render(&words, Some(0), Pages::ONE, 1.0)
            .expect("有候选应出图");
        assert_eq!(half.pixels[probe], theme.panel, "半透明面板不该被描边染灰");

        theme.set_opacity(0.0);
        popup.set_theme(theme);
        let clear = popup
            .render(&words, Some(0), Pages::ONE, 1.0)
            .expect("有候选应出图");
        assert_eq!(clear.pixels[probe], 0, "不透明度归零时面板应完全透明");
    }
}
