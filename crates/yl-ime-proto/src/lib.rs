//! Wayland 协议绑定。
//!
//! 这几个协议都不在 wayland-protocols 的稳定打包里（input-method-v2 被移到
//! experimental，virtual-keyboard-v1 只在 wlroots 里维护），所以 XML 直接
//! vendor 进仓库，编译期用 wayland-scanner 生成代码，不引入系统级依赖。
//!
//! input-method-v2 的 change_cause / content_hint 枚举引用了 text-input-v3，
//! 所以 text-input-v3 也一并生成，并以 `zwp_text_input_v3` 的名字重导出。

/// text-input-unstable-v3：只为给 input-method-v2 提供枚举定义。
pub mod text_input {
    #![allow(non_upper_case_globals)]

    use wayland_client;
    use wayland_client::protocol::*;

    pub mod __interfaces {
        use wayland_client::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("protocols/text-input-unstable-v3.xml");
    }
    use self::__interfaces::*;

    wayland_scanner::generate_client_code!("protocols/text-input-unstable-v3.xml");
}

/// zwp_input_method_v2 全套接口：
/// manager / input_method / popup_surface / keyboard_grab。
pub mod input_method {
    #![allow(non_upper_case_globals)]

    use wayland_client;
    use wayland_client::protocol::*;

    pub use crate::text_input::zwp_text_input_v3;

    pub mod __interfaces {
        use wayland_client::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("protocols/input-method-unstable-v2.xml");
    }
    use self::__interfaces::*;

    wayland_scanner::generate_client_code!("protocols/input-method-unstable-v2.xml");
}

/// zwp_virtual_keyboard_v1：把输入法没消费掉的按键原样回灌给应用，
/// 这样抓键盘时普通打字（英文、快捷键）不会被吞掉。
pub mod virtual_keyboard {
    #![allow(non_upper_case_globals)]

    use wayland_client;
    use wayland_client::protocol::*;

    pub mod __interfaces {
        use wayland_client::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("protocols/virtual-keyboard-unstable-v1.xml");
    }
    use self::__interfaces::*;

    wayland_scanner::generate_client_code!("protocols/virtual-keyboard-unstable-v1.xml");
}

/// wlr-layer-shell：外观设置浮层要挂在屏幕上，且不能影响任何窗口的布局。
///
/// `get_popup` 的参数是 xdg-shell 的弹窗，生成代码按 `super::xdg_popup`
/// 的路径引用，所以在模块内把 xdg-shell 的类型再导出一遍。
pub mod layer_shell {
    #![allow(non_upper_case_globals)]

    use wayland_client;
    use wayland_client::protocol::*;

    pub use crate::xdg_shell::{xdg_popup, xdg_positioner, xdg_surface};

    pub mod __interfaces {
        use wayland_client::protocol::__interfaces::*;
        // `get_popup` 的参数来自 xdg-shell，接口表也一并引进来。
        use crate::xdg_shell::__interfaces::*;
        wayland_scanner::generate_interfaces!("protocols/wlr-layer-shell-unstable-v1.xml");
    }
    use self::__interfaces::*;

    wayland_scanner::generate_client_code!("protocols/wlr-layer-shell-unstable-v1.xml");
}

/// xdg-shell：只给测试客户端开窗口用，输入法本身不创建普通窗口。
pub mod xdg_shell {
    #![allow(non_upper_case_globals)]

    use wayland_client;
    use wayland_client::protocol::*;

    pub mod __interfaces {
        use wayland_client::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("protocols/xdg-shell.xml");
    }
    use self::__interfaces::*;

    wayland_scanner::generate_client_code!("protocols/xdg-shell.xml");
}
