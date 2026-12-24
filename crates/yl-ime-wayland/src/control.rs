//! 与状态栏之间的通信通道。
//!
//! 两边只交换两样东西：一个 Unix domain socket 送指令，一个状态文件报
//! 当前中英文。全都是「写完就走、谁也不等谁」，输入法卡住也不会把状态栏
//! 冻住——那正是之前用 `fcitx5-remote` 时最难受的地方。
//!
//! 指令是一行纯文本：
//!
//! ```text
//! toggle                切换中英文
//! menu <x> <y> <edge>   弹出外观设置浮层
//! state                 回报当前状态（状态栏刚起来时对表用）
//! ```
//!
//! `menu` 的两个坐标不是屏幕绝对位置，而是「贴着哪条边、离这条边多远」：
//! 状态栏知道自己的图标离哪条边，却未必知道屏幕有多大（竖条只知道屏高），
//! 让输入法用自己的 output 尺寸换算成绝对位置，两边都不用猜。

use std::io::{self, Read};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::time::Duration;

/// 与状态栏约定的文件名，改这里要同步改 `components/yl-bar/src/ime.rs`。
const SOCKET_NAME: &str = "yl-ime.sock";
const STATE_NAME: &str = "yl-ime.state";

/// 读一条指令的上限。对端写完就关连接，超时只是防止有人把连接挂着不放。
const READ_TIMEOUT: Duration = Duration::from_millis(50);

/// 状态栏贴在哪条屏幕边。浮层从这条边往屏幕里排。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Top,
    Bottom,
    Left,
    Right,
}

impl Edge {
    fn parse(text: &str) -> Self {
        match text {
            "bottom" => Edge::Bottom,
            "left" => Edge::Left,
            "right" => Edge::Right,
            _ => Edge::Top,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    /// 切换中英文。
    Toggle,
    /// 弹出外观设置浮层。
    ///
    /// `x` / `y` 是距 `edge` 那条边的逻辑像素：上下栏用 `x` 表示图标中心的横
    /// 坐标、`y` 表示浮层离边多远；左右栏反过来。
    Menu { x: i32, y: i32, edge: Edge },
    /// 把当前状态写进状态文件。
    State,
}

fn runtime_dir() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|path| path.is_dir())
        .unwrap_or_else(std::env::temp_dir)
}

/// 状态文件路径：内容是 `chinese` 或 `english`。
pub fn state_path() -> PathBuf {
    runtime_dir().join(STATE_NAME)
}

pub struct Control {
    listener: UnixListener,
    path: PathBuf,
}

impl Control {
    /// 监听控制 socket。上一个实例没正常退出时 socket 文件会残留，
    /// 先删掉再 bind，否则 `bind` 直接报「地址已被占用」。
    pub fn bind() -> io::Result<Self> {
        let path = runtime_dir().join(SOCKET_NAME);
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path)?;
        listener.set_nonblocking(true)?;
        Ok(Self { listener, path })
    }

    /// 给主循环 `poll` 用的文件描述符。
    pub fn fd(&self) -> RawFd {
        self.listener.as_raw_fd()
    }

    /// 把已经到达的指令一次收完。非阻塞：没有连接就返回空。
    pub fn drain(&self) -> Vec<Command> {
        let mut commands = Vec::new();
        loop {
            let Ok((mut stream, _)) = self.listener.accept() else {
                break;
            };
            let _ = stream.set_read_timeout(Some(READ_TIMEOUT));
            if let Some(command) = parse(&read_line(&mut stream)) {
                commands.push(command);
            }
        }
        commands
    }
}

impl Drop for Control {
    fn drop(&mut self) {
        // socket 与状态文件都是「输入法还活着」的证据：进程一走就撤掉，
        // 状态栏那一格图标才会跟着消失。
        let _ = std::fs::remove_file(&self.path);
        let _ = std::fs::remove_file(state_path());
    }
}

/// 把当前中英文写进状态文件。
///
/// 状态栏用 inotify 盯着这个文件，写完就能立刻看到；没有 inotify 的环境下
/// 它退回每隔几秒采样一次，功能不变，只是慢一点。
pub fn write_state(chinese: bool) {
    let text = if chinese { "chinese" } else { "english" };
    if let Err(e) = std::fs::write(state_path(), text) {
        eprintln!("yl-ime: 写状态文件失败：{e}");
    }
}

/// 读到换行、连接结束或超时为止。拿到多少算多少。
fn read_line(stream: &mut UnixStream) -> String {
    let mut text = String::new();
    let mut chunk = [0u8; 64];
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                text.push_str(&String::from_utf8_lossy(&chunk[..n]));
                if text.contains('\n') || text.len() > 128 {
                    break;
                }
            }
            // 超时或出错：已经读到的部分照样解析。
            Err(_) => break,
        }
    }
    text
}

fn parse(text: &str) -> Option<Command> {
    let mut parts = text.split_whitespace();
    match parts.next()? {
        "toggle" => Some(Command::Toggle),
        "state" => Some(Command::State),
        "menu" => Some(Command::Menu {
            x: parts.next()?.parse().ok()?,
            y: parts.next()?.parse().ok()?,
            edge: Edge::parse(parts.next().unwrap_or("top")),
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_commands() {
        assert_eq!(parse("toggle\n"), Some(Command::Toggle));
        assert_eq!(parse("state\n"), Some(Command::State));
        assert_eq!(
            parse("menu 12 34 top\n"),
            Some(Command::Menu {
                x: 12,
                y: 34,
                edge: Edge::Top
            })
        );
        // 没写边就按顶栏处理：状态栏缺省就在顶上。
        assert_eq!(
            parse("menu 12 34\n"),
            Some(Command::Menu {
                x: 12,
                y: 34,
                edge: Edge::Top
            })
        );
        assert_eq!(
            parse("menu 12 34 right\n"),
            Some(Command::Menu {
                x: 12,
                y: 34,
                edge: Edge::Right
            })
        );
        // 少一个坐标就整条作废：位置错了不如不弹。
        assert_eq!(parse("menu 12\n"), None);
        assert_eq!(parse(""), None);
        assert_eq!(parse("nonsense\n"), None);
    }

    #[test]
    fn state_file_lives_in_runtime_dir() {
        assert!(state_path().ends_with("yl-ime.state"));
    }
}
