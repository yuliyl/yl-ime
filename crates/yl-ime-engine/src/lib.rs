//! 拼音引擎。
//!
//! 只做纯计算：音节切分、词库匹配、排序打分，不碰 IO 与系统状态，因此可完整
//! 单元测试，也能被任意前端复用。

mod dict;
mod engine;
mod syllable;

pub use dict::Dict;
pub use engine::{Candidate, Engine, Mode, PAGE};
pub use syllable::Syllables;
