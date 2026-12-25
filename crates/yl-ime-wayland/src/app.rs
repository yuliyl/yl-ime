//! 输入法前端：把协议事件翻译成引擎动作，再把结果画进候选窗。
//!
//! 按键经 `zwp_input_method_keyboard_grab_v2` 进入，引擎消费则改 preedit 与
//! commit_string（`zwp_input_method_v2`），不消费的经 `zwp_virtual_keyboard_v1`
//! 原样回灌。候选窗挂在 `zwp_input_popup_surface_v2` 上，位置由合成器决定。

use std::collections::HashSet;
use std::os::fd::{AsFd, AsRawFd};
use std::time::Instant;

use wayland_client::backend::ObjectId;
use wayland_client::protocol::{
    wl_buffer, wl_callback, wl_compositor, wl_keyboard, wl_output, wl_pointer, wl_registry, wl_seat,
    wl_shm, wl_shm_pool, wl_surface,
};
use wayland_client::backend::WaylandError;
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum};
use xkbcommon::xkb::Keysym;

use yl_ime_engine::{Engine, PAGE};
use yl_ime_proto::input_method::{
    zwp_input_method_keyboard_grab_v2, zwp_input_method_manager_v2, zwp_input_method_v2,
    zwp_input_popup_surface_v2,
};
use yl_ime_proto::layer_shell::{zwlr_layer_shell_v1, zwlr_layer_surface_v1};
use yl_ime_proto::virtual_keyboard::{zwp_virtual_keyboard_manager_v1, zwp_virtual_keyboard_v1};
use yl_ime_ui::{Hit, Pages, Popup, ACCENT_PRESETS, PRESETS, Settings};

use crate::config;
use crate::control::{self, Command, Control, Edge};
use crate::drawer::Slide;
use crate::keymap::Keyboard;
use crate::panel::Panel;
use crate::punct::Punct;
use crate::shm::Slot;
use crate::Error;



pub struct Ime {
    conn: Connection,
    queue: EventQueue<App>,
    app: App,
}

impl Ime {
    pub fn connect() -> Result<Self, Error> {
        let conn = Connection::connect_to_env().map_err(|e| Error::Connect(e.to_string()))?;
        let mut queue = conn.new_event_queue();
        let qh = queue.handle();

        let mut app = App::new()?;
        app.registry = Some(conn.display().get_registry(&qh, ()));

        queue
            .roundtrip(&mut app)
            .map_err(|e| Error::Protocol(format!("{e:?}")))?;

        app.setup(&qh)?;
        Ok(Self { conn, queue, app })
    }

    pub fn run(mut self) -> Result<(), Error> {
        let control = match Control::bind() {
            Ok(control) => Some(control),
            Err(e) => {
                eprintln!("yl-ime: 控制通道不可用（{e}），状态栏将无法切换输入法");
                None
            }
        };
        // 状态栏可能先于输入法启动，先写入当前状态。
        control::write_state(self.app.chinese);

        let qh = self.queue.handle();
        loop {
            // 先处理积压事件再等 IO，一次唤醒可消化同一批事件。
            while self
                .queue
                .dispatch_pending(&mut self.app)
                .map_err(|e| Error::Protocol(format!("{e:?}")))?
                > 0
            {}
            if self.app.quit {
                return Ok(());
            }
            self.queue
                .flush()
                .map_err(|e| Error::Protocol(format!("{e:?}")))?;

            let Some(guard) = self.queue.prepare_read() else {
                // 仅当其它线程在读同一连接时才会走到这里；本进程单线程，此处
                // 只是避免空转。
                std::thread::sleep(std::time::Duration::from_millis(1));
                continue;
            };
            // 同时等待 Wayland socket 与状态栏指令 socket。
            let control_fd = control.as_ref().map_or(-1, Control::fd);
            let mut fds = [
                libc::pollfd {
                    fd: guard.connection_fd().as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                },
                libc::pollfd {
                    fd: control_fd,
                    events: libc::POLLIN,
                    revents: 0,
                },
            ];
            // 动画期间按帧唤醒推进；静止时睡到有事件为止。
            let timeout = if self.animating() { 16 } else { -1 };
            // SAFETY: `fds` 是本地数组，`nfds` 与长度一致，poll 只回写 `revents`。
            let ready = unsafe {
                libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, timeout)
            };
            if ready < 0 {
                // 被信号打断属常态，重等一次即可。
                if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(Error::Protocol(format!(
                    "poll 失败：{}",
                    std::io::Error::last_os_error()
                )));
            }

            if ready == 0 {
                // 超时：无新事件，只推进一帧动画。
                drop(guard);
                self.app.paint_settings(&qh);
                continue;
            }

            if fds[0].revents != 0 {
                match guard.read() {
                    Ok(_) => {}
                    // 读不到数据不算错，下一轮继续等。
                    Err(WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                    Err(e) => return Err(Error::Protocol(format!("{e:?}"))),
                }
            } else {
                // 无 Wayland 事件，撤掉准备好的读取。
                drop(guard);
            }

            if fds[1].revents != 0 {
                if let Some(control) = control.as_ref() {
                    for command in control.drain() {
                        self.app.command(&qh, command);
                    }
                }
            }
        }
    }

    pub fn connection(&self) -> &Connection {
        &self.conn
    }

    /// 抽屉还在动：这时 `poll` 要按帧醒来，静止时则不设超时。
    fn animating(&self) -> bool {
        self.app
            .panel
            .as_ref()
            .is_some_and(|panel| panel.configured() && panel.is_animating())
    }
}

struct Output {
    _proxy: wl_output::WlOutput,
    scale: i32,
    /// 当前模式的像素尺寸，用于把浮层夹回屏幕。
    mode_width: i32,
    mode_height: i32,
}

pub(crate) struct App {
    registry: Option<wl_registry::WlRegistry>,
    compositor: Option<wl_compositor::WlCompositor>,
    shm: Option<wl_shm::WlShm>,
    seat: Option<wl_seat::WlSeat>,
    ime_manager: Option<zwp_input_method_manager_v2::ZwpInputMethodManagerV2>,
    vk_manager: Option<zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1>,
    outputs: Vec<Output>,

    input_method: Option<zwp_input_method_v2::ZwpInputMethodV2>,
    grab: Option<zwp_input_method_keyboard_grab_v2::ZwpInputMethodKeyboardGrabV2>,
    virtual_keyboard: Option<zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1>,
    popup_surface: Option<zwp_input_popup_surface_v2::ZwpInputPopupSurfaceV2>,
    surface: Option<wl_surface::WlSurface>,
    slot: Option<Slot>,
    keyboard: Option<Keyboard>,

    /// wlr-layer-shell：外观设置浮层挂在这里，候选窗不走它。
    layer_shell: Option<zwlr_layer_shell_v1::ZwlrLayerShellV1>,
    /// 只需指针：点色板、拖滑杆，不需要键盘。
    pointer: Option<wl_pointer::WlPointer>,
    /// 外观设置浮层内容；字体在首次右键时加载。
    settings: Option<Settings>,
    panel: Option<Panel>,
    /// 拖动滑杆时候选窗的重绘也并到帧节拍里，这里记一笔待补。
    popup_dirty: bool,

    popup: Popup,
    engine: Engine,
    /// 中文标点转换：半角进、全角出，引号需记开闭。
    punct: Punct,
    /// 被消费的 keycode，其抬起同样要吃掉，否则应用会收到孤立的抬起。
    consumed: HashSet<u32>,
    scale: i32,
    active: bool,
    /// `true` 时字母进拼音引擎，`false` 时全部放行打英文。
    chinese: bool,
    /// 按住的 Shift 键码，用于识别「单按 Shift」切中英。
    shift_key: Option<u32>,
    /// Shift 按住期间是否按过别的键；按过则不算切换手势。
    shift_used: bool,
    /// 自检：激活后主动上屏固定文字，用于确认链路通畅。
    selftest: bool,
    selftest_pending: bool,
    /// `commit` 的 serial 须等于已收到的 `done` 事件数，故自行计数。
    serial: u32,
    visible: bool,
    quit: bool,
}

impl App {
    fn new() -> Result<Self, Error> {
        Ok(Self {
            registry: None,
            compositor: None,
            shm: None,
            seat: None,
            ime_manager: None,
            vk_manager: None,
            outputs: Vec::new(),
            input_method: None,
            grab: None,
            virtual_keyboard: None,
            popup_surface: None,
            surface: None,
            slot: None,
            keyboard: None,
            layer_shell: None,
            pointer: None,
            settings: None,
            panel: None,
            popup_dirty: false,
            popup: Popup::new(config::load_theme())?,
            engine: Engine::new(PAGE),
            punct: Punct::new(),
            consumed: HashSet::new(),
            scale: 1,
            active: false,
            chinese: false,
            shift_key: None,
            shift_used: false,
            selftest: std::env::var_os("YL_IME_SELFTEST").is_some(),
            selftest_pending: false,
            serial: 0,
            visible: false,
            quit: false,
        })
    }

    /// 全局枚举完成后再建输入法对象。虚拟键盘可选：缺失仍能上屏，但普通按键
    /// 会被吞掉。
    fn setup(&mut self, qh: &QueueHandle<Self>) -> Result<(), Error> {
        let seat = self.seat.clone().ok_or(Error::MissingGlobal("wl_seat"))?;
        let manager = self
            .ime_manager
            .clone()
            .ok_or(Error::MissingGlobal("zwp_input_method_manager_v2"))?;
        if self.compositor.is_none() {
            return Err(Error::MissingGlobal("wl_compositor"));
        }
        if self.shm.is_none() {
            return Err(Error::MissingGlobal("wl_shm"));
        }

        self.input_method = Some(manager.get_input_method(&seat, qh, ()));
        self.virtual_keyboard = self
            .vk_manager
            .as_ref()
            .map(|vk| vk.create_virtual_keyboard(&seat, qh, ()));
        Ok(())
    }

    fn refresh_scale(&mut self) {
        self.scale = self
            .outputs
            .iter()
            .map(|output| output.scale)
            .max()
            .unwrap_or(1)
            .max(1);
    }

    /// grab 绑定当前输入上下文，故延到首次激活才做。
    fn ensure_grab(&mut self, qh: &QueueHandle<Self>) {
        if self.grab.is_some() {
            return;
        }
        let Some(input_method) = &self.input_method else {
            return;
        };
        self.grab = Some(input_method.grab_keyboard(qh, ()));
    }

    fn ensure_popup(&mut self, qh: &QueueHandle<Self>) {
        if self.popup_surface.is_some() {
            return;
        }
        let (Some(compositor), Some(input_method)) = (&self.compositor, &self.input_method) else {
            return;
        };
        let surface = compositor.create_surface(qh, ());
        self.popup_surface = Some(input_method.get_input_popup_surface(&surface, qh, ()));
        self.surface = Some(surface);
    }

    fn activate(&mut self, qh: &QueueHandle<Self>) {
        debug_log("收到 activate");
        self.active = true;
        self.selftest_pending = self.selftest;
        self.ensure_grab(qh);
        self.ensure_popup(qh);
        self.render(qh);
    }

    fn deactivate(&mut self, qh: &QueueHandle<Self>) {
        debug_log("收到 deactivate");
        self.active = false;
        self.engine.clear();
        self.consumed.clear();
        // 不释放抓取会让键盘继续被吞：输入法已失活，按键却仍到不了应用。
        if let Some(grab) = self.grab.take() {
            grab.release();
        }
        self.hide(qh);
    }

    fn sync_preedit(&self) {
        let Some(input_method) = &self.input_method else {
            return;
        };
        if !self.active {
            return;
        }
        // 组字串按音节插 `'`，交给应用画在光标处的文本流里，和 Win11 一致。
        //
        // 光标报在组字串**末尾**（`cursor_begin == cursor_end == 字节长度`），
        // 与 fcitx5 的做法一致：`waylandimserverv2.cpp` 里
        // `cursorStart = cursorEnd = preedit.textLength()`。协议里
        // `cursor_begin..cursor_end` 是一段区间，两端相等才是「一个插入点」；
        // 报成 `0..长度` 等于把整串标成选区，应用会把光标画在串首，看起来
        // 就是「文字跑到光标后面」。
        let preedit = self.engine.preedit();
        let end = preedit.len() as i32;
        input_method.set_preedit_string(preedit, end, end);
        input_method.commit(self.serial);
    }

    /// 把当前选中的候选上屏。
    ///
    /// 无候选但组字串仍在（如输入了不存在的拼音）时直接上屏原始字母，保证空格、
    /// 回车总能收尾组字，不会把用户困在 preedit 里。
    fn commit(&mut self, qh: &QueueHandle<Self>) {
        let text = match self.engine.take_selected() {
            Some(word) => word,
            None => {
                let raw = self.engine.buffer().to_owned();
                self.engine.clear();
                raw
            }
        };
        self.insert(&text, qh);
    }

    /// 直接上屏一段文本，不经过候选；标点与引号走这条。
    fn insert(&mut self, text: &str, qh: &QueueHandle<Self>) {
        debug_log(format!(
            "上屏 {text:?} active={} serial={}",
            self.active, self.serial
        ));
        if self.active && !text.is_empty() {
            if let Some(input_method) = &self.input_method {
                input_method.set_preedit_string(String::new(), 0, 0);
                input_method.commit_string(text.to_owned());
                input_method.commit(self.serial);
            }
        }
        self.render(qh);
    }

    fn after_edit(&mut self, qh: &QueueHandle<Self>) {
        self.sync_preedit();
        self.render(qh);
    }

    /// 自检只在首次激活后跑一次，避免反复向应用灌文字。
    fn run_selftest(&mut self) {
        if !self.selftest_pending || !self.active {
            return;
        }
        self.selftest_pending = false;
        let Some(input_method) = &self.input_method else {
            return;
        };
        input_method.commit_string("yl-ime 自检：上屏成功".to_owned());
        input_method.commit(self.serial);
        eprintln!("yl-ime: 自检已发送 commit_string");
    }

    fn hide(&mut self, _qh: &QueueHandle<Self>) {
        if !self.visible {
            return;
        }
        if let Some(surface) = &self.surface {
            surface.attach(None, 0, 0);
            surface.commit();
        }
        self.visible = false;
    }

    fn render(&mut self, qh: &QueueHandle<Self>) {
        if !self.active {
            self.hide(qh);
            return;
        }
        let words: Vec<&str> = self
            .engine
            .candidates()
            .iter()
            .map(|candidate| candidate.word.as_str())
            .collect();
        let selected = (!words.is_empty()).then(|| self.engine.selected());
        // 箭头灰态依赖当前页号与总页数。
        let pages = Pages {
            index: self.engine.page(),
            count: self.engine.page_count(),
        };
        let bitmap = self
            .popup
            .render(&words, selected, pages, self.scale as f32);
        match bitmap {
            Some(bitmap) => self.draw(qh, &bitmap),
            None => self.hide(qh),
        }
    }

    fn draw(&mut self, qh: &QueueHandle<Self>, bitmap: &yl_ime_ui::Bitmap) {
        let (Some(shm), Some(surface)) = (self.shm.clone(), self.surface.clone()) else {
            return;
        };
        let stale = self.slot.as_ref().map_or(true, |slot| {
            slot.width() != bitmap.width || slot.height() != bitmap.height
        });
        if stale {
            self.slot = Slot::new(&shm, qh, bitmap.width, bitmap.height).ok();
        }
        let Some(slot) = self.slot.as_mut() else {
            return;
        };
        let buffer = slot.write(bitmap);
        surface.set_buffer_scale(self.scale);
        surface.attach(Some(&buffer), 0, 0);
        surface.damage(0, 0, bitmap.width as i32, bitmap.height as i32);
        surface.commit();
        self.visible = true;
    }

    /// 键盘事件唯一入口：先问引擎，不要则原样回灌。
    fn handle_key(
        &mut self,
        qh: &QueueHandle<Self>,
        time: u32,
        key: u32,
        state: WEnum<wl_keyboard::KeyState>,
    ) {
        let pressed = match state {
            WEnum::Value(wl_keyboard::KeyState::Pressed) => true,
            WEnum::Value(_) | WEnum::Unknown(_) => false,
        };

        if !pressed {
            if self.shift_key == Some(key) {
                let used = self.shift_used;
                self.shift_key = None;
                self.shift_used = false;
                self.forward_key(time, key, 0);
                if !used {
                    self.toggle_language(qh);
                }
                return;
            }
            if self.consumed.remove(&key) {
                return;
            }
            self.forward_key(time, key, 0);
            return;
        }

        let sym = self.keyboard.as_ref().map(|keyboard| keyboard.sym(key));
        if matches!(sym, Some(sym) if sym == Keysym::Shift_L || sym == Keysym::Shift_R) {
            self.shift_key = Some(key);
            self.shift_used = false;
            self.forward_key(time, key, 1);
            return;
        }
        if self.shift_key.is_some() {
            self.shift_used = true;
        }

        if self.consume(key, qh) {
            debug_log(format!("吃掉按键 {key}"));
            self.consumed.insert(key);
            return;
        }
        debug_log(format!("放行按键 {key}"));
        self.forward_key(time, key, 1);
    }

    /// 返回 `true` 表示该按下已被输入法消费。
    fn consume(&mut self, key: u32, qh: &QueueHandle<Self>) -> bool {
        let Some(keyboard) = &self.keyboard else {
            return false;
        };
        let sym = keyboard.sym(key);
        let text = keyboard.text(key);
        let caps = keyboard.caps_lock();
        let composing = self.engine.composing();

        // 组合键一律放行；组字中先落盘，否则输入被吞。
        if keyboard.shortcut_held() {
            if composing {
                self.commit(qh);
            }
            return false;
        }

        // 大写锁定：中文模式下也按英文大写处理，一个键都不吃。Caps Lock 是键盘级
        // 的「打大写英文」，此时组拼音会打出一堆候选字；放行后应用侧同样处于锁定
        // 状态，落地的就是大写字母。
        if caps {
            if composing {
                self.commit(qh);
            }
            return false;
        }

        // 英文模式：一个键都不吃，原样交给应用。
        if !self.chinese {
            if composing {
                self.commit(qh);
            }
            return false;
        }

        debug_log(format!("组字中按键 key={key} text={text:?}"));

        if composing {
            match sym {
                Keysym::BackSpace => {
                    self.engine.backspace();
                    self.after_edit(qh);
                    return true;
                }
                Keysym::Escape => {
                    self.engine.clear();
                    self.after_edit(qh);
                    return true;
                }
                Keysym::space | Keysym::Return => {
                    self.commit(qh);
                    return true;
                }
                Keysym::Left | Keysym::Up => {
                    self.engine.move_selection(-1);
                    self.render(qh);
                    return true;
                }
                Keysym::Right | Keysym::Down => {
                    self.engine.move_selection(1);
                    self.render(qh);
                    return true;
                }
                // 翻页键：主/小键盘 `-`/`+`、方括号与 PageUp/PageDown。
                Keysym::Page_Up | Keysym::minus | Keysym::KP_Subtract | Keysym::underscore => {
                    self.turn_page(qh, -1);
                    return true;
                }
                Keysym::Page_Down
                | Keysym::plus
                | Keysym::KP_Add
                | Keysym::equal
                | Keysym::bracketleft
                | Keysym::bracketright => {
                    self.turn_page(qh, 1);
                    return true;
                }
                _ => {
                    // 布局把 `-`/`+` 映射成别的键值时，按字符兜底。
                    match text.as_str() {
                        "-" | "_" => {
                            self.turn_page(qh, -1);
                            return true;
                        }
                        "=" | "+" | "[" | "]" => {
                            self.turn_page(qh, 1);
                            return true;
                        }
                        _ => {}
                    }
                }
            }
            if let Some(index) = digit(&text) {
                if index < self.engine.candidates().len() {
                    self.engine.select(index);
                    self.commit(qh);
                    return true;
                }
            }
        }

        if let Some(letter) = letter(&text) {
            if self.engine.push_letter(letter) {
                self.after_edit(qh);
                return true;
            }
            // 引擎不接受该字母（如已达上限），先落盘再放行。
            if self.engine.composing() {
                self.commit(qh);
            }
            return false;
        }

        // 标点换成中文标点再上屏。
        if let Some(punct) = self.punct.map(&text) {
            if self.engine.composing() {
                self.commit(qh);
            }
            self.insert(punct, qh);
            return true;
        }

        // 其余（数字等）：先落盘再交给应用。
        if self.engine.composing() {
            self.commit(qh);
        }
        false
    }

    /// 翻页并重画候选窗。`delta` 为 `-1` 上一页、`1` 下一页。
    fn turn_page(&mut self, qh: &QueueHandle<Self>, delta: isize) {
        if delta < 0 {
            self.engine.page_up();
        } else {
            self.engine.page_down();
        }
        debug_log(format!(
            "翻到第 {}/{} 页",
            self.engine.page() + 1,
            self.engine.page_count()
        ));
        self.render(qh);
    }

    /// 单按 Shift 切换中英文。
    fn toggle_language(&mut self, qh: &QueueHandle<Self>) {
        if self.engine.composing() {
            self.commit(qh);
        }
        self.chinese = !self.chinese;
        debug_log(if self.chinese {
            "切到中文"
        } else {
            "切到英文"
        });
        // 状态栏图标依赖该状态文件，切完立即落盘。
        control::write_state(self.chinese);
        self.render(qh);
    }

    /// 屏幕逻辑尺寸，用于把「离边距离」换算成绝对位置并夹回屏幕内。拿不到返回 0，
    /// 由调用方兜底。
    fn screen_size(&self) -> (i32, i32) {
        let width = self
            .outputs
            .iter()
            .map(|output| output.mode_width / output.scale.max(1))
            .max()
            .unwrap_or(0);
        let height = self
            .outputs
            .iter()
            .map(|output| output.mode_height / output.scale.max(1))
            .max()
            .unwrap_or(0);
        (width, height)
    }

    /// 把浮层夹回屏幕内，四周至少留 `inset`。留白由状态栏给：浮层贴右缘时
    /// 要和状态栏自己的面板一样，离屏幕边留出同样的侧边距。
    fn clamp_to(&self, at: i32, size: i32, screen: i32, inset: i32) -> i32 {
        if screen <= 0 {
            return at.max(inset);
        }
        at.clamp(inset, (screen - size - inset).max(inset))
    }

    /// 状态栏发来的指令，业务逻辑在此落地。
    fn command(&mut self, qh: &QueueHandle<Self>, command: Command) {
        match command {
            Command::Toggle => self.toggle_language(qh),
            // 再点一次收起：右键既是打开也是关闭。
            Command::Menu {
                x,
                y,
                edge,
                inset,
                reserve,
            } => {
                if self.panel.as_ref().is_some_and(Panel::is_closing) {
                    // 收起途中再点：弹簧原路折返。
                    if let Some(panel) = self.panel.as_mut() {
                        panel.reopen();
                    }
                } else if self.panel.is_some() {
                    // 表面存在即视为打开中。
                    self.close_settings(qh);
                } else {
                    self.open_settings(qh, x, y, edge, inset, reserve);
                }
            }
            Command::State => control::write_state(self.chinese),
        }
    }

    /// 在状态栏图标旁弹出外观设置浮层。
    ///
    /// `(x, y)` 是「贴着 `edge` 离边多远」而非绝对坐标，这里用自身 output 尺寸
    /// 换算成左上角位置，再用 `inset` 夹回屏幕内。`reserve` 是状态栏让出的独占区
    /// 厚度，屏幕坐标扣掉它才是 layer 边距。
    fn open_settings(
        &mut self,
        qh: &QueueHandle<Self>,
        x: i32,
        y: i32,
        edge: Edge,
        inset: i32,
        reserve: i32,
    ) {
        let (Some(compositor), Some(shell)) = (self.compositor.clone(), self.layer_shell.clone())
        else {
            eprintln!("yl-ime: 合成器不支持 wlr-layer-shell，外观设置弹不出来");
            return;
        };
        // 字体加载开销大，首次右键时才做。
        if self.settings.is_none() {
            match Settings::new() {
                Ok(settings) => self.settings = Some(settings),
                Err(e) => {
                    eprintln!("yl-ime: 外观设置字体加载失败：{e}");
                    return;
                }
            }
        }
        let scale = self.scale;
        let Some((width, height)) = self
            .settings
            .as_ref()
            .map(|settings| settings.size(scale as f32))
        else {
            return;
        };
        let logical_width = (width / scale.max(1) as u32) as i32;
        let logical_height = (height / scale.max(1) as u32) as i32;
        let (screen_width, screen_height) = self.screen_size();
        // layer 边距从可用区边缘量起：栏贴在哪条边，那条边的可用区就缩了一圈，
        // 只有从这条边量的坐标要扣掉。表面按左上角锚定，只关心上、左两个边距。
        let (left, top) = match edge {
            Edge::Top => (x - logical_width / 2, y - reserve),
            Edge::Bottom => (
                x - logical_width / 2,
                screen_height - y - logical_height,
            ),
            Edge::Left => (x - reserve, y - logical_height / 2),
            Edge::Right => (
                screen_width - x - logical_width,
                y - logical_height / 2,
            ),
        };
        // 抽屉从贴边一侧推入：挂顶栏下方则自上而下，右侧弹出则自右向左。
        let slide = match edge {
            Edge::Top => Slide::Down,
            Edge::Bottom => Slide::Up,
            Edge::Left => Slide::Right,
            Edge::Right => Slide::Left,
        };
        let left = self.clamp_to(left, logical_width, screen_width, inset);
        // 纵向不另留白：上缘位置已由状态栏的边距给出，再夹一圈会和面板错开。
        let top = self.clamp_to(top, logical_height, screen_height, 0);
        // 每次打开新建表面、收起即销毁，避开复用表面时「attach 空 buffer 后
        // configure 不再来」的时序。
        self.panel = Some(Panel::create(&compositor, &shell, qh));
        let Some(panel) = self.panel.as_mut() else {
            return;
        };
        panel.show(left, top, width, height, scale, slide);
        // 表面建好即进场：首帧为完全收起态，之后按帧滑出。
        panel.open();
        self.paint_settings(qh);
    }

    /// 收起浮层：先播收回动画，播完再销毁表面。
    ///
    /// 配置即时生效，点色板、拖动松手、指针离开各落一次盘，此处只负责画面收回。
    fn close_settings(&mut self, qh: &QueueHandle<Self>) {
        let Some(panel) = self.panel.as_ref() else {
            return;
        };
        // 未 configure 过则无画面可收，直接拆除。
        let animatable = panel.configured() && panel.is_visible();
        if !animatable {
            self.panel = None;
            config::save_theme(self.popup.theme());
            self.flush_popup(qh);
            return;
        }
        if let Some(panel) = self.panel.as_mut() {
            panel.close();
        }
    }

    /// 重画设置浮层。未 configure 前不动，等事件到达再画。
    ///
    /// 每帧先推进抽屉再绘制：进场自收起态滑入，退场滑回边界后才销毁表面。
    fn paint_settings(&mut self, qh: &QueueHandle<Self>) {
        let Some(shm) = self.shm.clone() else {
            return;
        };
        let gone = match self.panel.as_mut() {
            Some(panel) if panel.configured() => {
                panel.sync(Instant::now());
                panel.is_gone()
            }
            _ => return,
        };
        if gone {
            // 收回动画结束：拆除表面，配置已落盘。
            self.panel = None;
            self.flush_popup(qh);
            return;
        }
        // 上一帧还在合成器手里就先不画：整块重绘要几毫秒，逐条指针事件跑一遍
        // 会把事件队列堵住，滑杆反而跟不上指针。这里只记一笔，等帧回调再补。
        if !self.panel.as_ref().is_some_and(Panel::ready) {
            if let Some(panel) = self.panel.as_mut() {
                panel.request();
            }
            return;
        }
        self.flush_popup(qh);
        let Some(panel) = self.panel.as_mut() else {
            return;
        };
        let Some(settings) = self.settings.as_mut() else {
            return;
        };
        let bitmap = settings.render(
            self.popup.theme(),
            panel.hover,
            panel.drag.is_some(),
            self.scale as f32,
        );
        panel.draw(&shm, qh, bitmap);
    }

    fn apply_background(&mut self, bg: [u8; 3], qh: &QueueHandle<Self>) {
        let mut theme = self.popup.theme().clone();
        theme.set_background(bg);
        self.popup.set_theme(theme);
        // 候选窗与设置浮层同步更新。
        self.render(qh);
        self.paint_settings(qh);
        // 点击即落盘。
        config::save_theme(self.popup.theme());
    }

    /// 改选中块底色；`None` 表示跟随面板底色自动推导。
    fn apply_accent(&mut self, accent: Option<[u8; 3]>, qh: &QueueHandle<Self>) {
        let mut theme = self.popup.theme().clone();
        theme.set_accent(accent);
        self.popup.set_theme(theme);
        self.render(qh);
        self.paint_settings(qh);
        config::save_theme(self.popup.theme());
    }

    fn apply_opacity(&mut self, opacity: f32, qh: &QueueHandle<Self>) {
        let mut theme = self.popup.theme().clone();
        theme.set_opacity(opacity);
        self.popup.set_theme(theme);
        // 拖动期间候选窗的重绘并到帧节拍里，避免每条指针事件都提交一次。
        self.popup_dirty = true;
        self.paint_settings(qh);
    }

    /// 改字号：候选窗的字宽字高都跟着变，设置浮层的标签也同步显示新值。
    fn apply_font(&mut self, px: f32, qh: &QueueHandle<Self>) {
        let mut theme = self.popup.theme().clone();
        theme.set_font_px(px);
        self.popup.set_theme(theme);
        self.popup_dirty = true;
        self.paint_settings(qh);
    }

    /// 补画拖动期间欠下的候选窗重绘，一帧至多一次。
    fn flush_popup(&mut self, qh: &QueueHandle<Self>) {
        if std::mem::take(&mut self.popup_dirty) {
            self.render(qh);
        }
    }

    /// 合成器交出下一帧：浮层若还积着一次更新，这时补画。
    fn panel_frame_done(&mut self, callback: &wl_callback::WlCallback, qh: &QueueHandle<Self>) {
        let Some(panel) = self.panel.as_mut() else {
            return;
        };
        if !panel.take_frame(callback) {
            return;
        }
        let dirty = panel.take_dirty();
        if dirty {
            self.paint_settings(qh);
        }
        self.flush_popup(qh);
    }

    /// 指针是否落在设置浮层上。事件坐标为逻辑坐标，命中测试用物理像素；抽屉
    /// 滑到一半时先换算回内容坐标，保证点中的是看到的那一块。
    fn panel_hit(&self, x: f64, y: f64) -> Option<Hit> {
        let scale = self.scale as f32;
        let (x, y) = self.panel_local(x, y);
        self.settings
            .as_ref()
            .and_then(|settings| settings.hit(x * scale, y * scale, scale))
    }

    fn panel_opacity(&self, x: f64) -> Option<f32> {
        let scale = self.scale as f32;
        let (x, _) = self.panel_local(x, 0.0);
        self.settings
            .as_ref()
            .map(|settings| settings.opacity_at(x * scale, scale))
    }

    fn panel_font(&self, x: f64) -> Option<f32> {
        let scale = self.scale as f32;
        let (x, _) = self.panel_local(x, 0.0);
        self.settings
            .as_ref()
            .map(|settings| settings.font_at(x * scale, scale))
    }

    /// 指针逻辑坐标换成浮层内容坐标。
    fn panel_local(&self, x: f64, y: f64) -> (f32, f32) {
        self.panel.as_ref().map_or((x as f32, y as f32), |panel| {
            panel.local_point(x as f32, y as f32)
        })
    }

    /// 浮层收起中不接受指针。
    fn panel_visible(&self) -> bool {
        self.panel
            .as_ref()
            .is_some_and(|panel| panel.is_visible() && !panel.is_closing())
    }

    fn panel_surface_id(&self) -> Option<ObjectId> {
        self.panel.as_ref().map(Panel::surface_id)
    }

    fn pointer_enter(&mut self, surface: ObjectId, x: f64, y: f64, qh: &QueueHandle<Self>) {
        if self.panel_surface_id().as_ref() != Some(&surface) {
            return;
        }
        let hover = self.panel_hit(x, y);
        if let Some(panel) = self.panel.as_mut() {
            panel.hover = hover;
        }
        self.paint_settings(qh);
    }

    fn pointer_motion(&mut self, x: f64, y: f64, qh: &QueueHandle<Self>) {
        if !self.panel_visible() {
            return;
        }
        // 拖滑杆只看横坐标。
        if let Some(drag) = self.panel.as_ref().and_then(|panel| panel.drag) {
            match drag {
                // 值没变就不重画：字号取整后同一格内的移动、以及不透明度的重复
                // 采样都会落在这里，省掉整帧重绘。
                Hit::Opacity => {
                    if let Some(opacity) = self.panel_opacity(x) {
                        if (opacity - self.popup.theme().opacity).abs() > f32::EPSILON {
                            self.apply_opacity(opacity, qh);
                        }
                    }
                }
                Hit::Font => {
                    if let Some(px) = self.panel_font(x) {
                        if (px - self.popup.theme().font_px).abs() > f32::EPSILON {
                            self.apply_font(px, qh);
                        }
                    }
                }
                Hit::Swatch(_) | Hit::AccentSwatch(_) => {}
            }
            return;
        }
        let hover = self.panel_hit(x, y);
        let current = self.panel.as_ref().and_then(|panel| panel.hover);
        if current == hover {
            return;
        }
        if let Some(panel) = self.panel.as_mut() {
            panel.hover = hover;
        }
        self.paint_settings(qh);
    }

    fn pointer_leave(&mut self, surface: ObjectId, qh: &QueueHandle<Self>) {
        if self.panel_surface_id().as_ref() != Some(&surface) || !self.panel_visible() {
            return;
        }
        if let Some(panel) = self.panel.as_mut() {
            panel.hover = None;
            panel.drag = None;
        }
        config::save_theme(self.popup.theme());
        self.paint_settings(qh);
    }

    fn pointer_button(
        &mut self,
        button: u32,
        state: WEnum<wl_pointer::ButtonState>,
        qh: &QueueHandle<Self>,
    ) {
        // 只认左键。
        const BTN_LEFT: u32 = 0x110;
        if button != BTN_LEFT || !self.panel_visible() {
            return;
        }
        if !matches!(state, WEnum::Value(wl_pointer::ButtonState::Pressed)) {
            // 松开滑杆才落盘。
            if self.panel.as_ref().is_some_and(|panel| panel.drag.is_some()) {
                if let Some(panel) = self.panel.as_mut() {
                    panel.drag = None;
                }
                config::save_theme(self.popup.theme());
                self.paint_settings(qh);
            }
            return;
        }
        match self.panel.as_ref().and_then(|panel| panel.hover) {
            Some(Hit::Swatch(index)) => {
                if let Some(bg) = PRESETS.get(index).copied() {
                    self.apply_background(bg, qh);
                }
            }
            Some(Hit::AccentSwatch(index)) => {
                if let Some(accent) = ACCENT_PRESETS.get(index).copied() {
                    self.apply_accent(accent, qh);
                }
            }
            Some(drag @ (Hit::Opacity | Hit::Font)) => {
                if let Some(panel) = self.panel.as_mut() {
                    panel.drag = Some(drag);
                }
            }
            None => {}
        }
    }

    fn forward_key(&self, time: u32, key: u32, state: u32) {
        if let Some(virtual_keyboard) = &self.virtual_keyboard {
            virtual_keyboard.key(time, key, state);
        }
    }

    fn forward_keymap(
        &self,
        format: wl_keyboard::KeymapFormat,
        fd: &std::os::fd::OwnedFd,
        size: u32,
    ) {
        if let Some(virtual_keyboard) = &self.virtual_keyboard {
            virtual_keyboard.keymap(format, fd.as_fd(), size);
        }
    }

    fn forward_modifiers(&self, depressed: u32, latched: u32, locked: u32, group: u32) {
        if let Some(virtual_keyboard) = &self.virtual_keyboard {
            virtual_keyboard.modifiers(depressed, latched, locked, group);
        }
    }
}

impl Drop for App {
    fn drop(&mut self) {
        if let Some(grab) = self.grab.take() {
            grab.release();
        }
        if let Some(popup_surface) = self.popup_surface.take() {
            popup_surface.destroy();
        }
        if let Some(surface) = self.surface.take() {
            surface.destroy();
        }
        if let Some(virtual_keyboard) = self.virtual_keyboard.take() {
            virtual_keyboard.destroy();
        }
        if let Some(input_method) = self.input_method.take() {
            input_method.destroy();
        }
        // 先拆浮层（它会销毁自己的 surface），再放掉指针。
        self.panel = None;
        if let Some(pointer) = self.pointer.take() {
            pointer.release();
        }
        self.slot = None;
    }
}

/// 仅当文本为单个 ASCII 字母时返回该字母。
fn letter(text: &str) -> Option<char> {
    let mut chars = text.chars();
    let first = chars.next()?;
    if chars.next().is_some() || !first.is_ascii_alphabetic() {
        return None;
    }
    Some(first)
}

/// 数字 1..=9 映射到候选下标 0..=8。
fn digit(text: &str) -> Option<usize> {
    let mut chars = text.chars();
    let first = chars.next()?;
    if chars.next().is_some() || !('1'..='9').contains(&first) {
        return None;
    }
    Some((first as u8 - b'1') as usize)
}

impl Dispatch<wl_registry::WlRegistry, ()> for App {
    fn event(
        app: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        else {
            return;
        };
        match interface.as_str() {
            "wl_compositor" => {
                app.compositor = Some(registry.bind(name, version.min(4), qh, ()));
            }
            "wl_shm" => {
                app.shm = Some(registry.bind(name, version.min(1), qh, ()));
            }
            "wl_seat" => {
                if app.seat.is_none() {
                    app.seat = Some(registry.bind(name, version.min(7), qh, ()));
                }
            }
            "wl_output" => {
                let index = app.outputs.len();
                let proxy = registry.bind::<wl_output::WlOutput, usize, Self>(
                    name,
                    version.min(4),
                    qh,
                    index,
                );
                app.outputs.push(Output {
                    _proxy: proxy,
                    scale: 1,
                    mode_width: 0,
                    mode_height: 0,
                });
            }
            "zwp_input_method_manager_v2" => {
                app.ime_manager = Some(registry.bind(name, 1, qh, ()));
            }
            "zwp_virtual_keyboard_manager_v1" => {
                app.vk_manager = Some(registry.bind(name, 1, qh, ()));
            }
            "zwlr_layer_shell_v1" => {
                app.layer_shell = Some(registry.bind(name, version.min(4), qh, ()));
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_output::WlOutput, usize> for App {
    fn event(
        app: &mut Self,
        _: &wl_output::WlOutput,
        event: wl_output::Event,
        index: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_output::Event::Scale { factor } => {
                if let Some(output) = app.outputs.get_mut(*index) {
                    output.scale = factor;
                }
            }
            wl_output::Event::Mode { width, height, .. } => {
                if let Some(output) = app.outputs.get_mut(*index) {
                    output.mode_width = width;
                    output.mode_height = height;
                }
            }
            wl_output::Event::Done => app.refresh_scale(),
            _ => {}
        }
    }
}

impl Dispatch<wl_compositor::WlCompositor, ()> for App {
    fn event(
        _: &mut Self,
        _: &wl_compositor::WlCompositor,
        _: <wl_compositor::WlCompositor as wayland_client::Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_shm::WlShm, ()> for App {
    fn event(
        _: &mut Self,
        _: &wl_shm::WlShm,
        _: wl_shm::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_shm_pool::WlShmPool, ()> for App {
    fn event(
        _: &mut Self,
        _: &wl_shm_pool::WlShmPool,
        _: <wl_shm_pool::WlShmPool as wayland_client::Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_buffer::WlBuffer, ()> for App {
    fn event(
        _: &mut Self,
        _: &wl_buffer::WlBuffer,
        _: wl_buffer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_callback::WlCallback, ()> for App {
    fn event(
        app: &mut Self,
        callback: &wl_callback::WlCallback,
        event: wl_callback::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let wl_callback::Event::Done { .. } = event else {
            return;
        };
        app.panel_frame_done(callback, qh);
    }
}

impl Dispatch<wl_surface::WlSurface, ()> for App {
    fn event(
        _: &mut Self,
        _: &wl_surface::WlSurface,
        _: wl_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for App {
    fn event(
        app: &mut Self,
        seat: &wl_seat::WlSeat,
        event: wl_seat::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let wl_seat::Event::Capabilities { capabilities } = event else {
            return;
        };
        let WEnum::Value(capabilities) = capabilities else {
            return;
        };
        // 设置浮层依赖指针交互，无指针则不建。
        if capabilities.contains(wl_seat::Capability::Pointer) && app.pointer.is_none() {
            app.pointer = Some(seat.get_pointer(qh, ()));
        }
    }
}

impl Dispatch<zwp_input_method_manager_v2::ZwpInputMethodManagerV2, ()> for App {
    fn event(
        _: &mut Self,
        _: &zwp_input_method_manager_v2::ZwpInputMethodManagerV2,
        _: <zwp_input_method_manager_v2::ZwpInputMethodManagerV2 as wayland_client::Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1, ()> for App {
    fn event(
        _: &mut Self,
        _: &zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1,
        _: <zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1 as wayland_client::Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1, ()> for App {
    fn event(
        _: &mut Self,
        _: &zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1,
        _: <zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1 as wayland_client::Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<zwp_input_popup_surface_v2::ZwpInputPopupSurfaceV2, ()> for App {
    fn event(
        _: &mut Self,
        _: &zwp_input_popup_surface_v2::ZwpInputPopupSurfaceV2,
        _: zwp_input_popup_surface_v2::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        // text_input_rectangle 只是提示文本光标落在表面里的哪一块。
        // 候选窗的位置完全交给合成器决定，内容始终画在 (0,0)，所以这里不用它。
    }
}

impl Dispatch<zwp_input_method_v2::ZwpInputMethodV2, ()> for App {
    fn event(
        app: &mut Self,
        _: &zwp_input_method_v2::ZwpInputMethodV2,
        event: zwp_input_method_v2::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            zwp_input_method_v2::Event::Done => {
                app.serial += 1;
                app.run_selftest();
            }
            zwp_input_method_v2::Event::Activate => app.activate(qh),
            zwp_input_method_v2::Event::Deactivate => app.deactivate(qh),
            zwp_input_method_v2::Event::Unavailable => {
                eprintln!("yl-ime: 合成器拒绝了输入法请求，退出");
                app.quit = true;
            }
            _ => {}
        }
    }
}

impl Dispatch<zwp_input_method_keyboard_grab_v2::ZwpInputMethodKeyboardGrabV2, ()> for App {
    fn event(
        app: &mut Self,
        _: &zwp_input_method_keyboard_grab_v2::ZwpInputMethodKeyboardGrabV2,
        event: zwp_input_method_keyboard_grab_v2::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            zwp_input_method_keyboard_grab_v2::Event::Keymap { format, fd, size } => {
                let WEnum::Value(format) = format else {
                    return;
                };
                debug_log(format!("收到 keymap，格式 {format:?}，{size} 字节"));
                app.forward_keymap(format, &fd, size);
                match Keyboard::new(format, fd, size) {
                    Ok(Some(keyboard)) => app.keyboard = Some(keyboard),
                    Ok(None) => eprintln!("yl-ime: 不支持的 keymap 格式，按键将全部放行"),
                    Err(e) => eprintln!("yl-ime: keymap 解析失败：{e}"),
                }
            }
            zwp_input_method_keyboard_grab_v2::Event::Key {
                time, key, state, ..
            } => app.handle_key(qh, time, key, state),
            zwp_input_method_keyboard_grab_v2::Event::Modifiers {
                mods_depressed,
                mods_latched,
                mods_locked,
                group,
                ..
            } => {
                if let Some(keyboard) = app.keyboard.as_mut() {
                    keyboard.update_mask(mods_depressed, mods_latched, mods_locked, group);
                }
                app.forward_modifiers(mods_depressed, mods_latched, mods_locked, group);
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_pointer::WlPointer, ()> for App {
    fn event(
        app: &mut Self,
        _: &wl_pointer::WlPointer,
        event: wl_pointer::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            wl_pointer::Event::Enter {
                surface,
                surface_x,
                surface_y,
                ..
            } => app.pointer_enter(surface.id(), surface_x, surface_y, qh),
            wl_pointer::Event::Leave { surface, .. } => app.pointer_leave(surface.id(), qh),
            wl_pointer::Event::Motion {
                surface_x,
                surface_y,
                ..
            } => app.pointer_motion(surface_x, surface_y, qh),
            wl_pointer::Event::Button { button, state, .. } => {
                app.pointer_button(button, state, qh)
            }
            _ => {}
        }
    }
}

impl Dispatch<zwlr_layer_shell_v1::ZwlrLayerShellV1, ()> for App {
    fn event(
        _: &mut Self,
        _: &zwlr_layer_shell_v1::ZwlrLayerShellV1,
        _: <zwlr_layer_shell_v1::ZwlrLayerShellV1 as wayland_client::Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        // 该全局只有请求，没有事件。
    }
}

impl Dispatch<zwlr_layer_surface_v1::ZwlrLayerSurfaceV1, ()> for App {
    fn event(
        app: &mut Self,
        layer: &zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
        event: zwlr_layer_surface_v1::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_layer_surface_v1::Event::Configure { serial, .. } => {
                layer.ack_configure(serial);
                // 只认当前这块浮层的 configure：上一块已经销毁，它迟到的
                // configure 不该把新表面标成「可以画了」。
                let current = app
                    .panel
                    .as_mut()
                    .filter(|panel| panel.layer_id() == layer.id());
                let Some(panel) = current else {
                    return;
                };
                panel.set_configured(true);
                app.paint_settings(qh);
            }
            zwlr_layer_surface_v1::Event::Closed => {
                let current = app
                    .panel
                    .as_ref()
                    .is_some_and(|panel| panel.layer_id() == layer.id());
                if current {
                    // 表面已经被合成器收走，没什么可动画的了，直接拆。
                    app.panel = None;
                    config::save_theme(app.popup.theme());
                }
            }
            _ => {}
        }
    }
}

/// 排查日志，仅在设置 `YL_IME_DEBUG` 时输出。
fn debug_log(message: impl std::fmt::Display) {
    if std::env::var_os("YL_IME_DEBUG").is_some() {
        eprintln!("yl-ime[debug]: {message}");
    }
}
