//! 外观配置的落盘与读取：`~/.config/yl-ime/theme.toml`。
//!
//! 只存用户在设置浮层里改过的东西（底色与不透明度）。文件不存在、读不动、
//! 内容写坏，一律退回默认主题：外观设置不该成为输入法起不来的理由。

use std::path::PathBuf;

use yl_ime_ui::{Theme, ThemeFile};

fn config_dir() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config"))
        })
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn theme_path() -> PathBuf {
    config_dir().join("yl-ime").join("theme.toml")
}

pub fn load_theme() -> Theme {
    let mut theme = Theme::default();
    if let Ok(text) = std::fs::read_to_string(theme_path()) {
        ThemeFile::from_toml(&text).apply(&mut theme);
    }
    theme
}

pub fn save_theme(theme: &Theme) {
    let path = theme_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let text = ThemeFile::from_theme(theme).to_toml();
    if let Err(e) = std::fs::write(&path, text) {
        eprintln!("yl-ime: 保存外观设置失败：{e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_path_sits_under_yl_ime() {
        let path = theme_path();
        assert!(path.ends_with("yl-ime/theme.toml"), "{path:?}");
    }

    #[test]
    fn missing_file_falls_back_to_default() {
        // 只验默认值，不碰真实配置：把 HOME 指到一个空目录。
        std::env::set_var("HOME", "/nonexistent-home-for-test");
        std::env::remove_var("XDG_CONFIG_HOME");
        assert_eq!(load_theme().bg, Theme::default().bg);
    }
}
