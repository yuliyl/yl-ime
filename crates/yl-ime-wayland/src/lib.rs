//! Wayland 前端。
//!
//! 只依赖标准 Wayland 协议（input-method-v2 / virtual-keyboard-v1），
//! 因此 niri、sway、KWin 之类实现了这些协议的合成器都能直接跑，
//! 不需要任何合成器私有接口，也不需要 X11。

mod app;
mod config;
mod control;
mod drawer;
mod keymap;
mod panel;
mod punct;
mod shm;

pub use app::Ime;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("无法连接 Wayland 合成器：{0}")]
    Connect(String),
    #[error("合成器没有提供必要的全局对象：{0}")]
    MissingGlobal(&'static str),
    #[error("协议通信失败：{0}")]
    Protocol(String),
    #[error("共享内存失败：{0}")]
    Shm(String),
    #[error("字体加载失败：{0}")]
    Font(#[from] yl_ime_ui::FontError),
}
