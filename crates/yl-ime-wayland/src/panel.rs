//! 外观设置浮层：一块挂在 overlay 层的 layer surface。
//!
//! 用 layer-shell 而不是输入法自带的 popup surface：候选窗的位置由合成器
//! 跟着光标走，而设置浮层要钉在状态栏下方，跟光标没关系。
//!
//! 浮层不做键盘交互：上面只有点色板、拖滑杆两件事，按键全部留给应用。
//!
//! 进出场和状态栏的托盘菜单一样走抽屉：表面尺寸在整段动画里保持不变，内容
//! 沿滑动轴整体平移，移出表面的部分被裁掉，看起来就是一块面板从贴边的那一侧
//! 推出来、收回去时再原样推回边界。

use std::time::Instant;

use wayland_client::backend::ObjectId;
use wayland_client::protocol::{wl_compositor, wl_shm, wl_surface};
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
        }
    }

    /// 摆到屏幕逻辑坐标 (x, y)，左上角对齐，并把整套状态发给合成器。
    ///
    /// `slide` 是抽屉的推进方向：贴着哪条边就从那侧滑进来。
    ///
    /// 每块表面只在打开时用一次：收起时整块表面直接销毁，下次打开重新建一块。
    /// 复用同一块表面就得处理「attach 空 buffer 后合成器把状态清回默认、而新的
    /// configure 又不保证会再来」的时序，重走一遍重建就没有这个问题——新建的
    /// layer surface 首次提交后一定会收到 configure，画得出来。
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
        // 负的独占区：浮层压在别的窗口上，但不许合成器为此缩别人的可用区域。
        self.layer.set_exclusive_zone(-1);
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

    /// 推回抽屉。收到底不等于表面可以销毁，[`Panel::is_gone`] 才是那个信号。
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
    /// 整块内容是「平移」出去的，逆变换就是把这段位移减回去：命中逻辑一个
    /// 像素都不用改，抽屉滑到一半点下去，仍落在看到的那一块上。只在动画期间
    /// 换算：停稳后位移本来就是 `0`，多算一次反而引入误差。
    pub fn local_point(&self, x: f32, y: f32) -> (f32, f32) {
        if !self.drawer.is_animating() {
            return (x, y);
        }
        let (dx, dy) = self.offset();
        (x - dx, y - dy)
    }

    pub fn draw(&mut self, shm: &wl_shm::WlShm, qh: &QueueHandle<App>, bitmap: &Bitmap) {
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
        self.surface.commit();
        self.visible = true;
    }
}

impl Drop for Panel {
    fn drop(&mut self) {
        self.layer.destroy();
        self.surface.destroy();
        self.slot = None;
    }
}
