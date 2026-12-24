//! 候选窗与设置浮层的绘制。
//!
//! 输出「预乘 ARGB8888」位图，前端直接塞进 wl_shm buffer；不依赖 cairo / skia
//! 之类的重型栈，也不依赖合成器私有接口。

mod canvas;
mod font;
mod popup;
mod settings;
mod theme;

pub use canvas::{Bitmap, Color};
pub use font::{FontError, Fonts};
pub use popup::{Pages, Popup};
pub use settings::{Hit, ACCENT_PRESETS, PRESETS, Settings};
pub use theme::{Theme, ThemeFile};
