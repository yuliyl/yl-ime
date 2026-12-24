//! 最小的 text-input-v3 客户端，专门用来验证 yl-ime 的整条链路。
//!
//! 它开一个灰色小窗口并请求文本输入焦点，yl-ime 提交的字符串会以
//! `收到上屏文本：…` 打印到 stderr——这就是「上屏成功」的机器可读证据。

use std::fs::File;
use std::io;
use std::os::fd::{AsFd, AsRawFd, FromRawFd};

use wayland_client::protocol::wl_keyboard;
use wayland_client::protocol::{
    wl_buffer, wl_compositor, wl_registry, wl_seat, wl_shm, wl_shm_pool, wl_surface,
};
use wayland_client::{Connection, Dispatch, QueueHandle};

use yl_ime_proto::text_input::zwp_text_input_manager_v3::ZwpTextInputManagerV3;
use yl_ime_proto::text_input::zwp_text_input_v3::ZwpTextInputV3;
use yl_ime_proto::virtual_keyboard::zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1;
use yl_ime_proto::virtual_keyboard::zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1;
use yl_ime_proto::xdg_shell::xdg_surface::XdgSurface;
use yl_ime_proto::xdg_shell::xdg_toplevel::XdgToplevel;
use yl_ime_proto::xdg_shell::xdg_wm_base::XdgWmBase;

const WIDTH: u32 = 320;
const HEIGHT: u32 = 140;

#[derive(Default)]
struct Client {
    registry: Option<wl_registry::WlRegistry>,
    compositor: Option<wl_compositor::WlCompositor>,
    shm: Option<wl_shm::WlShm>,
    seat: Option<wl_seat::WlSeat>,
    wm_base: Option<XdgWmBase>,
    ti_manager: Option<ZwpTextInputManagerV3>,
    surface: Option<wl_surface::WlSurface>,
    xdg_surface: Option<XdgSurface>,
    toplevel: Option<XdgToplevel>,
    text_input: Option<ZwpTextInputV3>,
    vk_manager: Option<ZwpVirtualKeyboardManagerV1>,
    vk: Option<ZwpVirtualKeyboardV1>,
    pool: Option<wl_shm_pool::WlShmPool>,
    buffer: Option<wl_buffer::WlBuffer>,
    preedit: String,
    committed: bool,
}

fn main() -> io::Result<()> {
    let conn = Connection::connect_to_env()
        .map_err(|e| io::Error::new(io::ErrorKind::Other, e.to_string()))?;
    let mut queue = conn.new_event_queue();
    let qh = queue.handle();

    let mut client = Client::default();
    client.registry = Some(conn.display().get_registry(&qh, ()));
    queue
        .roundtrip(&mut client)
        .map_err(|e| io::Error::new(io::ErrorKind::Other, format!("{e:?}")))?;
    client.build(&qh)?;
    let typing = std::env::args().nth(1);
    queue
        .roundtrip(&mut client)
        .map_err(|e| io::Error::new(io::ErrorKind::Other, format!("{e:?}")))?;

    eprintln!("textclient: 窗口已显示，等待输入法上屏");
    if let Some(keys) = typing {
        std::thread::sleep(std::time::Duration::from_millis(400));
        queue
            .roundtrip(&mut client)
            .map_err(|e| io::Error::new(io::ErrorKind::Other, format!("{e:?}")))?;
        client.type_text(&keys)?;
    }
    loop {
        queue
            .blocking_dispatch(&mut client)
            .map_err(|e| io::Error::new(io::ErrorKind::Other, format!("{e:?}")))?;
        if client.committed {
            return Ok(());
        }
    }
}

impl Client {
    fn build(&mut self, qh: &QueueHandle<Self>) -> io::Result<()> {
        let (Some(compositor), Some(shm), Some(wm_base), Some(manager)) = (
            self.compositor.as_ref(),
            self.shm.as_ref(),
            self.wm_base.as_ref(),
            self.ti_manager.as_ref(),
        ) else {
            return Err(io::Error::new(
                io::ErrorKind::Other,
                "合成器缺少 wl_compositor / wl_shm / xdg_wm_base / text_input_manager_v3",
            ));
        };

        let surface = compositor.create_surface(qh, ());
        let xdg_surface = wm_base.get_xdg_surface(&surface, qh, ());
        let toplevel = xdg_surface.get_toplevel(qh, ());
        toplevel.set_title("yl-ime 测试输入框".to_owned());
        toplevel.set_app_id("yl-ime-textclient".to_owned());
        surface.commit();

        let (pool, buffer) = solid_buffer(shm, qh)?;
        self.pool = Some(pool);
        self.buffer = Some(buffer);
        self.surface = Some(surface);
        self.xdg_surface = Some(xdg_surface);
        self.toplevel = Some(toplevel);

        if let Some(seat) = &self.seat {
            self.text_input = Some(manager.get_text_input(seat, qh, ()));
            if let Some(vk_manager) = &self.vk_manager {
                self.vk = Some(vk_manager.create_virtual_keyboard(seat, qh, ()));
            }
        }
        Ok(())
    }
}

impl Client {
    fn type_text(&self, keys: &str) -> io::Result<()> {
        let Some(vk) = self.vk.as_ref() else {
            eprintln!("textclient: 合成器没有虚拟键盘，跳过模拟输入");
            return Ok(());
        };
        self.upload_keymap(vk)?;
        let mut time = 0u32;
        for ch in keys.chars() {
            let code = evdev_code(ch)?;
            vk.key(time, code, wl_keyboard::KeyState::Pressed as u32);
            vk.key(time, code, wl_keyboard::KeyState::Released as u32);
            time += 40;
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
        vk.key(time, 57, wl_keyboard::KeyState::Pressed as u32);
        vk.key(time, 57, wl_keyboard::KeyState::Released as u32);
        eprintln!("textclient: 已模拟键入「{keys}」+ 空格");
        Ok(())
    }

    fn upload_keymap(&self, vk: &ZwpVirtualKeyboardV1) -> io::Result<()> {
        let ctx = xkbcommon::xkb::Context::new(xkbcommon::xkb::CONTEXT_NO_FLAGS);
        let keymap = xkbcommon::xkb::Keymap::new_from_names(
            &ctx,
            "",
            "",
            "us",
            "",
            None,
            xkbcommon::xkb::KEYMAP_COMPILE_NO_FLAGS,
        )
        .ok_or_else(|| io::Error::new(io::ErrorKind::Other, "无法生成 us 键位表"))?;
        let text = keymap.get_as_string(xkbcommon::xkb::KEYMAP_FORMAT_TEXT_V1);
        let mut name = Vec::from(b"yl-ime-keymap\0".as_slice());
        // SAFETY: `name` 以 NUL 结尾；fd 由本次调用接管。
        let fd = unsafe { libc::memfd_create(name.as_mut_ptr().cast(), libc::MFD_CLOEXEC) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let mut file = unsafe { File::from_raw_fd(fd) };
        io::Write::write_all(&mut file, text.as_bytes())?;
        vk.keymap(
            wl_keyboard::KeymapFormat::XkbV1,
            file.as_fd(),
            text.len() as u32,
        );
        Ok(())
    }
}

fn evdev_code(ch: char) -> io::Result<u32> {
    let code = match ch {
        'a' => 30,
        'b' => 48,
        'c' => 46,
        'd' => 32,
        'e' => 18,
        'f' => 33,
        'g' => 34,
        'h' => 35,
        'i' => 23,
        'j' => 36,
        'k' => 37,
        'l' => 38,
        'm' => 50,
        'n' => 49,
        'o' => 24,
        'p' => 25,
        'q' => 16,
        'r' => 19,
        's' => 31,
        't' => 20,
        'u' => 22,
        'v' => 47,
        'w' => 17,
        'x' => 45,
        'y' => 21,
        'z' => 44,
        ' ' => 57,
        other => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("不支持的按键 {other:?}"),
            ))
        }
    };
    Ok(code)
}

fn solid_buffer<D>(
    shm: &wl_shm::WlShm,
    qh: &QueueHandle<D>,
) -> io::Result<(wl_shm_pool::WlShmPool, wl_buffer::WlBuffer)>
where
    D: Dispatch<wl_shm_pool::WlShmPool, ()> + Dispatch<wl_buffer::WlBuffer, ()> + 'static,
{
    let stride = WIDTH as usize * 4;
    let len = stride * HEIGHT as usize;
    let mut name = Vec::from(b"yl-ime-textclient\0".as_slice());
    // SAFETY: `name` 以 NUL 结尾；fd 归本次调用所有。
    let fd = unsafe { libc::memfd_create(name.as_mut_ptr().cast(), libc::MFD_CLOEXEC) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    let file = unsafe { File::from_raw_fd(fd) };
    file.set_len(len as u64)?;
    // SAFETY: 映射覆盖刚设好的文件长度。
    let map = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            len,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_SHARED,
            file.as_raw_fd(),
            0,
        )
    };
    if map == libc::MAP_FAILED {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `map` 覆盖 `len` 字节，写入范围在区间内。
    unsafe {
        std::ptr::write_bytes(map.cast::<u8>(), 0x30, len);
        let alpha = map.cast::<u8>();
        for i in (0..len).step_by(4) {
            *alpha.add(i + 3) = 0xff;
        }
        libc::munmap(map, len);
    }

    let pool = shm.create_pool(file.as_fd(), len as i32, qh, ());
    let buffer = pool.create_buffer(
        0,
        WIDTH as i32,
        HEIGHT as i32,
        stride as i32,
        wl_shm::Format::Argb8888,
        qh,
        (),
    );
    Ok((pool, buffer))
}

impl Dispatch<wl_registry::WlRegistry, ()> for Client {
    fn event(
        client: &mut Self,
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
                client.compositor = Some(registry.bind(name, version.min(4), qh, ()))
            }
            "wl_shm" => client.shm = Some(registry.bind(name, version.min(1), qh, ())),
            "wl_seat" => client.seat = Some(registry.bind(name, version.min(7), qh, ())),
            "xdg_wm_base" => client.wm_base = Some(registry.bind(name, version.min(4), qh, ())),
            "zwp_virtual_keyboard_manager_v1" => {
                client.vk_manager = Some(registry.bind(name, version.min(1), qh, ()))
            }
            "zwp_text_input_manager_v3" => {
                client.ti_manager = Some(registry.bind(name, version.min(1), qh, ()))
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_compositor::WlCompositor, ()> for Client {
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

impl Dispatch<wl_shm::WlShm, ()> for Client {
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

impl Dispatch<wl_shm_pool::WlShmPool, ()> for Client {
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

impl Dispatch<wl_buffer::WlBuffer, ()> for Client {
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

impl Dispatch<wl_surface::WlSurface, ()> for Client {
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

impl Dispatch<wl_seat::WlSeat, ()> for Client {
    fn event(
        _: &mut Self,
        _: &wl_seat::WlSeat,
        _: wl_seat::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<XdgWmBase, ()> for Client {
    fn event(
        _: &mut Self,
        wm_base: &XdgWmBase,
        event: <XdgWmBase as wayland_client::Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use yl_ime_proto::xdg_shell::xdg_wm_base::Event;
        if let Event::Ping { serial } = event {
            wm_base.pong(serial);
        }
    }
}

impl Dispatch<XdgSurface, ()> for Client {
    fn event(
        client: &mut Self,
        xdg_surface: &XdgSurface,
        event: <XdgSurface as wayland_client::Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use yl_ime_proto::xdg_shell::xdg_surface::Event;
        let Event::Configure { serial } = event else {
            return;
        };
        xdg_surface.ack_configure(serial);
        let (Some(surface), Some(buffer)) = (client.surface.as_ref(), client.buffer.as_ref())
        else {
            return;
        };
        surface.attach(Some(buffer), 0, 0);
        surface.damage(0, 0, WIDTH as i32, HEIGHT as i32);
        surface.commit();
    }
}

impl Dispatch<XdgToplevel, ()> for Client {
    fn event(
        _: &mut Self,
        _: &XdgToplevel,
        _: <XdgToplevel as wayland_client::Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwpTextInputManagerV3, ()> for Client {
    fn event(
        _: &mut Self,
        _: &ZwpTextInputManagerV3,
        _: <ZwpTextInputManagerV3 as wayland_client::Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwpVirtualKeyboardManagerV1, ()> for Client {
    fn event(
        _: &mut Self,
        _: &ZwpVirtualKeyboardManagerV1,
        _: <ZwpVirtualKeyboardManagerV1 as wayland_client::Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwpVirtualKeyboardV1, ()> for Client {
    fn event(
        _: &mut Self,
        _: &ZwpVirtualKeyboardV1,
        _: <ZwpVirtualKeyboardV1 as wayland_client::Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwpTextInputV3, ()> for Client {
    fn event(
        client: &mut Self,
        text_input: &ZwpTextInputV3,
        event: <ZwpTextInputV3 as wayland_client::Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use yl_ime_proto::text_input::zwp_text_input_v3::Event;
        match event {
            Event::Enter { .. } => {
                text_input.enable();
                text_input.set_cursor_rectangle(8, 8, 2, 16);
                text_input.commit();
            }
            Event::Leave { .. } => {
                text_input.disable();
                text_input.commit();
            }
            Event::PreeditString { text, .. } => {
                if let Some(text) = text {
                    client.preedit = text;
                    eprintln!("textclient: 预编辑「{}」", client.preedit);
                }
            }
            Event::CommitString { text } => {
                if let Some(text) = text {
                    eprintln!("textclient: 收到上屏文本「{text}」");
                    client.committed = true;
                }
            }
            _ => {}
        }
    }
}
