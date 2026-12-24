//! 与状态栏之间的通信通道。
//!
//! 两边只交换两样东西：Unix domain socket 送指令，状态文件报当前中英文。
//! 两侧都是「写完就走、互不等待」，输入法卡住不会连带冻住状态栏。
//!
//! 指令是一行纯文本：
//!
//! ```text
//! toggle                                 切换中英文
//! menu <x> <y> <edge> <inset> <reserve>  弹出外观设置浮层
//! state                                  回报当前状态（状态栏刚起来时对表用）
//! ```
//!
//! `menu` 的坐标不是屏幕绝对位置，而是「贴着哪条边、离边多远」：状态栏知道图标
//! 的位置，却未必知道屏幕尺寸（竖条只知屏高），换算成绝对位置由输入法用自己的
//! output 尺寸完成。`inset` 是浮层与屏幕边缘的最小留白，状态栏按自己的侧边距给，
//! 浮层贴右边时才能和状态栏的面板对齐。`reserve` 是状态栏在贴靠边让出的独占区
//! 厚度：layer 边距从可用区边缘量起，屏幕坐标要先扣掉这一圈。

use std::io::{self, Read};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::time::Duration;

/// 与状态栏约定的文件名，改这里要同步改 `components/yl-bar/src/ime.rs`。
const SOCKET_NAME: &str = "yl-ime.sock";
const STATE_NAME: &str = "yl-ime.state";

/// 读一条指令的上限；超时仅用于防止连接被挂住不放。
const READ_TIMEOUT: Duration = Duration::from_millis(50);

/// 指令里缺 `inset` 时的留白，与不带该字段的旧状态栏行为一致。
const LEGACY_INSET: i32 = 8;

/// 指令里缺 `reserve` 时不扣减：旧状态栏给的 `y` 本身就是边距。
const LEGACY_RESERVE: i32 = 0;

/// 状态栏贴靠的屏幕边，浮层从这条边向屏幕内排布。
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
    /// `x` / `y` 是距 `edge` 的逻辑像素：上下栏的 `x` 为图标中心横坐标、`y` 为浮层
    /// 离边距离；左右栏相反。`inset` 为浮层与屏幕边缘的最小留白，`reserve` 为状态栏
    /// 在贴靠边让出的独占区厚度。
    Menu {
        x: i32,
        y: i32,
        edge: Edge,
        inset: i32,
        reserve: i32,
    },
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
    /// 监听控制 socket。上个实例异常退出会残留 socket 文件，须先删再 bind，
    /// 否则报地址已被占用。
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
        // socket 与状态文件是「输入法存活」的证据，进程退出即撤掉，状态栏图标随之消失。
        let _ = std::fs::remove_file(&self.path);
        let _ = std::fs::remove_file(state_path());
    }
}

/// 把当前中英文写进状态文件。
///
/// 状态栏用 inotify 监视该文件；无 inotify 时退回定期采样，功能不变，只是延迟略高。
pub fn write_state(chinese: bool) {
    let text = if chinese { "chinese" } else { "english" };
    if let Err(e) = std::fs::write(state_path(), text) {
        eprintln!("yl-ime: 写状态文件失败：{e}");
    }
}

/// 读到换行、连接结束或超时为止，已读部分照常解析。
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
            // 老版本状态栏不带留白与独占区，沿用旧行为。
            inset: parts
                .next()
                .and_then(|text| text.parse().ok())
                .unwrap_or(LEGACY_INSET),
            reserve: parts
                .next()
                .and_then(|text| text.parse().ok())
                .unwrap_or(LEGACY_RESERVE),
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
            parse("menu 12 34 top 12 34\n"),
            Some(Command::Menu {
                x: 12,
                y: 34,
                edge: Edge::Top,
                inset: 12,
                reserve: 34
            })
        );
        // 缺省边按顶栏处理，缺省留白与独占区沿用旧值。
        assert_eq!(
            parse("menu 12 34\n"),
            Some(Command::Menu {
                x: 12,
                y: 34,
                edge: Edge::Top,
                inset: LEGACY_INSET,
                reserve: LEGACY_RESERVE
            })
        );
        assert_eq!(
            parse("menu 12 34 right 12 0\n"),
            Some(Command::Menu {
                x: 12,
                y: 34,
                edge: Edge::Right,
                inset: 12,
                reserve: 0
            })
        );
        // 缺任一坐标即整条作废，位置错误不如不弹。
        assert_eq!(parse("menu 12\n"), None);
        assert_eq!(parse(""), None);
        assert_eq!(parse("nonsense\n"), None);
    }

    #[test]
    fn state_file_lives_in_runtime_dir() {
        assert!(state_path().ends_with("yl-ime.state"));
    }
}
