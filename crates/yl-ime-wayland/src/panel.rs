//! 外观设置浮层：一块挂在 overlay 层的 layer surface。
//!
//! 用 layer-shell 而非输入法的 popup surface：候选窗位置由合成器跟着光标走，
//! 设置浮层则钉在状态栏旁，与光标无关。
//!
//! 浮层不做键盘交互，按键全部留给应用；进出场走抽屉动画，表面尺寸全程不变，
//! 内容沿滑动轴平移，移出部分被裁掉。

use std::time::Instant;

use wayland_client::backend::ObjectId;
use wayland_client::protocol::{wl_callback, wl_compositor, wl_shm, wl_surface};
use wayland_client::{Proxy, QueueHandle};

use yl_ime_proto::layer_shell::{zwlr_layer_shell_v1, zwlr_layer_surface_v1};
use yl_ime_ui::{Bitmap, Hit};

use crate::app::App;
use crate::drawer::{Drawer, Slide};
use crate::shm::Slot;

pub struct Panel {
    surface: wl_surface::WlSurface,
    layer: zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
    slot: Option<Slot>,
    width: u32,
    height: u32,
    /// 合成器 configure 过才能 attach buffer。
    configured: bool,
    visible: bool,
    /// 从哪条边推出来，决定抽屉的平移方向。
    slide: Slide,
    drawer: Drawer,
    /// 指针当前落在哪一块，由前端维护。
    pub hover: Option<Hit>,
    /// 正在拖哪条滑杆，`None` 表示没在拖。
    pub drag: Option<Hit>,
    /// 已挂出、尚未回调的帧：合成器还在用上一帧时，新的绘制先挂在这里。
    frame: Option<wl_callback::WlCallback>,
    /// 挂起期间又来了新内容。
    dirty: bool,
}

impl Panel {
    /// 建一块新的浮层表面。尺寸、位置与交互策略在 [`Panel::show`] 里整套下发。
    pub fn create(
        compositor: &wl_compositor::WlCompositor,
        shell: &zwlr_layer_shell_v1::ZwlrLayerShellV1,
        qh: &QueueHandle<App>,
    ) -> Self {
        let surface = compositor.create_surface(qh, ());
        let layer = shell.get_layer_surface(
            &surface,
            None,
            zwlr_layer_shell_v1::Layer::Overlay,
            "yl-ime-settings".to_owned(),
            qh,
            (),
        );
        Self {
            surface,
            layer,
            slot: None,
            width: 0,
            height: 0,
            configured: false,
            visible: false,
            slide: Slide::Down,
            drawer: Drawer::new(),
            hover: None,
            drag: None,
            frame: None,
            dirty: false,
        }
    }

    /// 摆到屏幕逻辑坐标 (x, y)，左上角对齐，并把整套状态发给合成器。
    ///
    /// 每块表面只用一次，收起即销毁。复用同一块表面需处理「attach 空 buffer 后
    /// 合成器把状态清回默认、而新 configure 不保证再来」的时序；新建的 layer
    /// surface 首次提交后必定收到 configure。
    pub fn show(
        &mut self,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
        scale: i32,
        slide: Slide,
    ) {
        self.layer.set_anchor(
            zwlr_layer_surface_v1::Anchor::Top
                | zwlr_layer_surface_v1::Anchor::Left,
        );
        self.layer.set_keyboard_interactivity(
            zwlr_layer_surface_v1::KeyboardInteractivity::None,
        );
        // 0 表示不预留空间，但仍在可用区内排布：边距从状态栏切走一圈后的边缘量起，
        // 才和状态栏自己的浮层落在同一条线上。-1 会改为按屏幕边缘摆，上边距少扣
        // 那一圈，浮层就压到栏上。
        self.layer.set_exclusive_zone(0);
        self.layer.set_size(width, height);
        // 锚点是左上角，只有上边距与左边距有意义。
        self.layer.set_margin(y, 0, 0, x);
        self.surface.set_buffer_scale(scale.max(1));
        self.width = width;
        self.height = height;
        self.slide = slide;
        self.drawer = Drawer::new();
        self.slot = None;
        self.configured = false;
        self.surface.commit();
    }

    pub fn surface_id(&self) -> ObjectId {
        self.surface.id()
    }

    /// 浮层角色对象的 id：用来把迟到的 configure / closed 事件认回本表面。
    pub fn layer_id(&self) -> ObjectId {
        self.layer.id()
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn configured(&self) -> bool {
        self.configured
    }

    pub fn set_configured(&mut self, configured: bool) {
        self.configured = configured;
    }

    /// 拉开抽屉：面板从贴边的一侧滑进来。
    pub fn open(&mut self) {
        self.drawer.open();
    }

    /// 推回抽屉。收到底不等于可销毁表面，[`Panel::is_gone`] 才是该信号。
    pub fn close(&mut self) {
        self.drawer.close();
    }

    /// 退场演到一半又被叫回来：弹簧从当前位置接着推，原路折返。
    pub fn reopen(&mut self) {
        self.drawer.open();
    }

    pub fn is_closing(&self) -> bool {
        self.drawer.is_closing()
    }

    pub fn is_animating(&self) -> bool {
        self.drawer.is_animating()
    }

    /// 退场已经跑完，表面可以销毁了。
    pub fn is_gone(&self) -> bool {
        self.drawer.is_gone()
    }

    /// 推进一帧，返回是否还有动画在跑。
    pub fn sync(&mut self, now: Instant) -> bool {
        self.drawer.sync(now)
    }

    /// 整块内容这一帧要平移多少像素：行程取滑动轴上的表面长度。
    fn offset(&self) -> (f32, f32) {
        let travel = match self.slide {
            Slide::Down | Slide::Up => self.height as f32,
            Slide::Right | Slide::Left => self.width as f32,
        };
        let shift = self.drawer.offset(travel);
        let (mx, my) = self.slide.motion();
        (mx * shift, my * shift)
    }

    /// 表面本地坐标换回内容坐标。
    ///
    /// 整块内容靠平移移出，逆变换即把位移减回去，命中逻辑无需改动：滑到一半时
    /// 点下去仍落在看到的那一块。只在动画期间换算，停稳后位移为 `0`。
    pub fn local_point(&self, x: f32, y: f32) -> (f32, f32) {
        if !self.drawer.is_animating() {
            return (x, y);
        }
        let (dx, dy) = self.offset();
        (x - dx, y - dy)
    }

    /// 上一帧是否已被合成器取走。
    ///
    /// 未取走时不该开始绘制：指针事件按输入设备频率到达，逐条重画会把提交堆到
    /// 没人看的帧上，滑杆反而跟不上指针。
    pub fn ready(&self) -> bool {
        self.frame.is_none()
    }

    /// 记一笔待补绘制，等这一帧上屏后的回调再画。
    pub fn request(&mut self) {
        self.dirty = true;
    }

    pub fn draw(&mut self, shm: &wl_shm::WlShm, qh: &QueueHandle<App>, bitmap: &Bitmap) {
        if !self.ready() {
            self.request();
            return;
        }
        // 动画期间把整块内容平移出去；表面尺寸不动，裁切交给位图边界。
        let (dx, dy) = self.offset();
        let stale = self.slot.as_ref().map_or(true, |slot| {
            slot.width() != bitmap.width || slot.height() != bitmap.height
        });
        if stale {
            self.slot = Slot::new(shm, qh, bitmap.width, bitmap.height).ok();
        }
        let Some(slot) = self.slot.as_mut() else {
            return;
        };
        let shifted;
        let frame = if dx == 0.0 && dy == 0.0 {
            bitmap
        } else {
            shifted = bitmap.shifted(dx.round() as i32, dy.round() as i32);
            &shifted
        };
        let buffer = slot.write(frame);
        self.surface.attach(Some(&buffer), 0, 0);
        self.surface
            .damage(0, 0, bitmap.width as i32, bitmap.height as i32);
        // 回调要在 commit 之前挂，才对得上这一帧的呈现时刻。
        self.frame = Some(self.surface.frame(qh, ()));
        self.surface.commit();
        self.dirty = false;
        self.visible = true;
    }

    /// 收下合成器交回的帧回调；不是本表面挂出的那一只就返回 `false`。
    pub fn take_frame(&mut self, callback: &wl_callback::WlCallback) -> bool {
        let mine = self
            .frame
            .as_ref()
            .is_some_and(|frame| frame.id() == callback.id());
        if mine {
            self.frame = None;
        }
        mine
    }

    /// 上一帧之后是否还积着一次没画的新内容。
    pub fn take_dirty(&mut self) -> bool {
        std::mem::take(&mut self.dirty)
    }
}

impl Drop for Panel {
    fn drop(&mut self) {
        self.frame = None;
        self.layer.destroy();
        self.surface.destroy();
        self.slot = None;
    }
}
