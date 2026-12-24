//! 把合成器下发的 keymap 编译成 xkbcommon 状态机。
//!
//! 输入法自己也得有一套键盘状态：Shift 有没有按着、这个键当前对应哪个
//! 字符、Ctrl 是不是组合键的一部分——这些都只有 xkb 的布局与修饰键语义
//! 才能回答，光靠 Wayland 给的原始 keycode 是答不出来的。

use std::io;
use std::os::fd::OwnedFd;

use wayland_client::protocol::wl_keyboard;
use xkbcommon::xkb::{self, Context, Keycode, Keymap, Keysym, State};

pub struct Keyboard {
    /// `Keymap` 与 `State` 内部只持有裸指针，生命周期必须由本结构兜住。
    _context: Context,
    _keymap: Keymap,
    state: State,
}

impl Keyboard {
    /// 合成器给的是 `xkb_v1` 纯文本 keymap；其它格式直接放弃，
    /// 此时前端会退回「所有按键原样放行」。
    pub fn new(
        format: wl_keyboard::KeymapFormat,
        fd: OwnedFd,
        size: u32,
    ) -> io::Result<Option<Self>> {
        if format != wl_keyboard::KeymapFormat::XkbV1 {
            return Ok(None);
        }
        let context = Context::new(xkb::CONTEXT_NO_FLAGS);
        // SAFETY: `fd` 是合成器刚下发的 memfd，长度由 `size` 声明；
        // 调用后所有权移交 xkbcommon，它只做只读映射。
        let keymap = unsafe {
            Keymap::new_from_fd(
                &context,
                fd,
                size as usize,
                xkb::KEYMAP_FORMAT_TEXT_V1,
                xkb::KEYMAP_COMPILE_NO_FLAGS,
            )?
        };
        let Some(keymap) = keymap else {
            return Ok(None);
        };
        let state = State::new(&keymap);
        Ok(Some(Self {
            _context: context,
            _keymap: keymap,
            state,
        }))
    }

    /// Wayland 的 `group` 就是 xkb 的锁定布局，其余布局分量恒为 0。
    pub fn update_mask(&mut self, depressed: u32, latched: u32, locked: u32, group: u32) {
        self.state
            .update_mask(depressed, latched, locked, 0, 0, group);
    }

    /// Wayland keycode 比 X11 keycode 小 8，这是协议里的历史约定。
    fn code(key: u32) -> Keycode {
        Keycode::new(key + 8)
    }

    pub fn sym(&self, key: u32) -> Keysym {
        self.state.key_get_one_sym(Self::code(key))
    }

    pub fn text(&self, key: u32) -> String {
        self.state.key_get_utf8(Self::code(key))
    }

    /// 是否按着会让按键变成组合键的修饰键，这类按键一律不吃。
    pub fn shortcut_held(&self) -> bool {
        ["Control", "Alt", "Super"].iter().any(|name| {
            self.state
                .mod_name_is_active(name, xkb::STATE_MODS_EFFECTIVE)
        })
    }
}
