//! 拼音引擎。
//!
//! 只做纯计算：音节切分、词库匹配、排序打分，不碰任何 IO 与系统状态，
//! 因此可以完整地做单元测试，也能被任意前端（Wayland / 未来的 RDP 等）复用。

mod dict;
mod engine;
mod syllable;

pub use dict::Dict;
pub use engine::{Candidate, Engine, Mode, PAGE};
pub use syllable::Syllables;
