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

    /// Caps Lock 是否锁着。
    ///
    /// 锁着时前端该当「英文大写」处理：不吃键、不组字，按键原样回灌；
    /// 应用自己的键盘状态里 Lock 也是锁着的，于是打出来的就是大写字母。
    /// 认 `Lock` 这个修饰名而不是写死位掩码，键位表里把 Caps Lock 改成
    /// Ctrl 的用户会自动落到「没有大写锁定」这一支。
    pub fn caps_lock(&self) -> bool {
        self.state
            .mod_name_is_active("Lock", xkb::STATE_MODS_EFFECTIVE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 标准 evdev 键位表里 Lock 是第二位：Shift=1、Lock=2、Control=4。
    const LOCK: u32 = 2;

    /// 拿系统的 `us` 键位表造一台键盘。没有 xkb 数据的机器返回 `None`，
    /// 那是环境缺件，不该算代码错。
    fn us_keyboard() -> Option<Keyboard> {
        let context = Context::new(xkb::CONTEXT_NO_FLAGS);
        let keymap = Keymap::new_from_names(
            &context,
            "evdev",
            "pc105",
            "us",
            "",
            None,
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        )?;
        let state = State::new(&keymap);
        Some(Keyboard {
            _context: context,
            _keymap: keymap,
            state,
        })
    }

    #[test]
    fn caps_lock_turns_letters_uppercase() {
        let Some(mut keyboard) = us_keyboard() else {
            return;
        };
        // 30 是 evdev 的 KEY_A。
        assert_eq!(keyboard.text(30), "a");
        assert!(!keyboard.caps_lock());

        keyboard.update_mask(0, 0, LOCK, 0);
        assert!(keyboard.caps_lock(), "锁定后该认出 Caps Lock");
        assert_eq!(keyboard.text(30), "A", "锁定后字母该变大写");

        keyboard.update_mask(0, 0, 0, 0);
        assert!(!keyboard.caps_lock(), "解锁后该恢复");
        assert_eq!(keyboard.text(30), "a");
    }
}
