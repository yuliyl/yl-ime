//! 候选窗绘制。
//!
//! 输出的是「预乘 ARGB8888」位图，前端拿到后直接塞进 wl_shm buffer，
//! 不依赖 cairo / skia 之类的重型栈，也不依赖任何合成器私有接口。

mod canvas;
mod font;
mod popup;
mod settings;
mod theme;

pub use canvas::{Bitmap, Color};
pub use font::{FontError, Fonts};
pub use popup::{Pages, Popup};
pub use settings::{Hit, PRESETS, Settings};
pub use theme::{Theme, ThemeFile};
