//! 抽屉式进出场。
//!
//! 和状态栏的托盘菜单同一套手感：一条 `0 → 1` 的进度弹簧驱动
//! `位移 = 行程 × (1 − 进度)`，整块内容沿滑动轴整体平移，不缩放也不淡入。
//! 参数取状态栏抽屉用的那组：刚度 700、阻尼比 0.9（`[700, 2 × 0.9 × √700]`），
//! 收到底再销毁表面，中途折返时弹簧从当前位置和当前速度接着推。

use std::time::Instant;

/// 弹簧刚度与阻尼比，和状态栏抽屉一致。
const STIFFNESS: f32 = 700.0;
const DAMPING: f32 = 0.9;
/// 弹簧收敛的位置阈值（相对位移量）。
const SETTLE_POSITION: f32 = 0.002;
/// 弹簧收敛的速度阈值（相对位移量每秒）。
const SETTLE_VELOCITY: f32 = 0.01;
/// 单次步进允许的最大时间，防止切回窗口时一帧吃掉整段动画。
const MAX_STEP: f32 = 1.0 / 15.0;
/// 积分子步长，半隐式欧拉在这个尺度下稳定。
const SUBSTEP: f32 = 1.0 / 240.0;

/// 面板从哪条边推出来：决定平移轴与方向。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slide {
    Down,
    Up,
    Right,
    Left,
}

impl Slide {
    /// 内容从收起位置滑到落位时走的方向（单位向量）。
    pub fn motion(self) -> (f32, f32) {
        match self {
            Slide::Down => (0.0, 1.0),
            Slide::Up => (0.0, -1.0),
            Slide::Right => (1.0, 0.0),
            Slide::Left => (-1.0, 0.0),
        }
    }
}

/// 一条进度弹簧，外加「展开过没有」的记号。
#[derive(Clone, Copy, Debug)]
pub struct Drawer {
    /// `0` 完全收起、`1` 完全展开。
    value: f32,
    velocity: f32,
    target: f32,
    /// 收敛阈值按位移量缩放，和状态栏的弹簧一套判定。
    scale: f32,
    open: bool,
    /// 是否展开过。区分「刚建出来、还没呼出过」与「正在退场」：两者的
    /// `open` 都是 `false`，但只有后者才该被当成「正在收起」。
    shown: bool,
    /// 上一帧时间；`None` 表示还没同步过，首帧不推进。
    last: Option<Instant>,
}

impl Drawer {
    /// 建一个收起的抽屉：进度 `0`，展开要显式 [`Drawer::open`]。
    pub fn new() -> Self {
        Self {
            value: 0.0,
            velocity: 0.0,
            target: 0.0,
            scale: 1.0,
            open: false,
            shown: false,
            last: None,
        }
    }

    /// 拉开抽屉。已经展开时什么都不做：换内容不该重放一遍进场。退场演到
    /// 一半被叫回来时，弹簧从当前位置和当前速度接着推，屏幕上看到的是原路
    /// 折返，而不是先跳回收起态再重新滑出来。
    pub fn open(&mut self) {
        if self.open {
            return;
        }
        self.open = true;
        self.shown = true;
        self.retarget(1.0);
    }

    /// 推回抽屉。收到底不等于表面可以销毁，[`Drawer::is_gone`] 才是那个
    /// 信号：退场期间必须继续提交帧，否则抽屉会在半路上被整块抹掉。
    pub fn close(&mut self) {
        if !self.open {
            return;
        }
        self.open = false;
        self.retarget(0.0);
    }

    /// 换目标值；时间戳的处理集中在这一处。
    fn retarget(&mut self, target: f32) {
        // 弹簧还在跑时沿用上一帧时间戳，折返这一帧才接得上；停稳后重新起算，
        // 免得把「闲置了很久」的那段时间当成一帧吃掉。
        if !self.is_animating() {
            self.last = None;
        }
        if (target - self.target).abs() > 1e-4 {
            self.scale = (target - self.value).abs().max(1.0);
            self.target = target;
        }
    }

    /// 当前进度，`0` 收起、`1` 展开。夹在 `[0, 1]` 内：弹簧那点回弹不该让
    /// 面板越过终态，露出一条本不该有的缝。
    pub fn progress(&self) -> f32 {
        self.value.clamp(0.0, 1.0)
    }

    /// 这一帧整块内容要沿滑动轴平移多少像素（负值朝收起的方向）。
    ///
    /// `travel` 取表面在滑动轴上的长度：收起时整块刚好退到表面边界之外，
    /// 一个像素都不剩，于是被表面自然裁掉。
    pub fn offset(&self, travel: f32) -> f32 {
        -(1.0 - self.progress()) * travel.max(0.0)
    }

    /// 正在退场。还没呼出过的抽屉不算「正在退场」，它的 `open` 同样是
    /// `false`，但那是初始态，不是动画。
    pub fn is_closing(&self) -> bool {
        self.shown && !self.open
    }

    /// 还有动画要推进。
    pub fn is_animating(&self) -> bool {
        (self.target - self.value).abs() > SETTLE_POSITION * self.scale
            || self.velocity.abs() > SETTLE_VELOCITY * self.scale
    }

    /// 退场已经跑完，表面可以销毁了。
    pub fn is_gone(&self) -> bool {
        self.is_closing() && !self.is_animating()
    }

    /// 推进一帧，返回是否还有动画在跑。
    pub fn sync(&mut self, now: Instant) -> bool {
        let dt = match self.last {
            Some(last) => now.saturating_duration_since(last).as_secs_f32(),
            None => 0.0,
        };
        self.last = Some(now);
        self.step(dt);
        self.is_animating()
    }

    fn step(&mut self, dt: f32) {
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }
        let mut remaining = dt.min(MAX_STEP);
        let omega = STIFFNESS.sqrt();
        while remaining > 0.0 {
            let h = remaining.min(SUBSTEP);
            let accel =
                STIFFNESS * (self.target - self.value) - 2.0 * DAMPING * omega * self.velocity;
            self.velocity += accel * h;
            self.value += self.velocity * h;
            remaining -= h;
        }
        if !self.is_animating() {
            self.snap_to(self.target);
        }
    }

    fn snap_to(&mut self, value: f32) {
        self.value = value;
        self.velocity = 0.0;
        self.target = value;
        self.scale = 1.0;
    }
}

impl Default for Drawer {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// 按 16ms 一帧推进，`clock` 在同一个测试里单调往前走。
    fn run(drawer: &mut Drawer, clock: &mut Instant, frames: u32) {
        for _ in 0..frames {
            *clock += Duration::from_millis(16);
            drawer.sync(*clock);
        }
    }

    #[test]
    fn fresh_drawer_is_retracted_and_still() {
        let drawer = Drawer::new();
        assert_eq!(drawer.progress(), 0.0);
        assert!(!drawer.is_animating());
        assert!(!drawer.is_closing());
        assert!(!drawer.is_gone());
    }

    #[test]
    fn opening_slides_to_full_and_settles() {
        let mut drawer = Drawer::new();
        let mut clock = Instant::now();
        drawer.open();
        assert!(drawer.is_animating(), "拉开之后弹簧应当开始跑");
        run(&mut drawer, &mut clock, 60);
        assert_eq!(drawer.progress(), 1.0);
        assert!(!drawer.is_animating());
        assert!(!drawer.is_closing());
        assert_eq!(drawer.offset(200.0), 0.0, "展开后不该有位移");
    }

    #[test]
    fn closing_retracts_and_reports_gone() {
        let mut drawer = Drawer::new();
        let mut clock = Instant::now();
        drawer.open();
        run(&mut drawer, &mut clock, 60);
        drawer.close();
        assert!(drawer.is_closing());
        run(&mut drawer, &mut clock, 60);
        assert_eq!(drawer.progress(), 0.0);
        assert!(drawer.is_gone(), "收到底之后表面才可以销毁");
        assert_eq!(drawer.offset(200.0), -200.0, "收起时整块退到边界之外");
    }

    /// 退场演到一半再拉开：进度不该跳回收起态，而是从当前位置接着往回涨。
    ///
    /// 弹簧不会瞬间反向：折返后的头几帧速度还是负的，进度会先略微下探，等
    /// 加速度把速度扳过来才开始回升。所以这里不要求逐帧单调，只要求「不跳
    /// 回 0」并且很快重新涨回去。
    #[test]
    fn reopening_mid_close_comes_back_out() {
        let mut drawer = Drawer::new();
        let mut clock = Instant::now();
        drawer.open();
        run(&mut drawer, &mut clock, 60);
        drawer.close();
        run(&mut drawer, &mut clock, 4);
        assert!(drawer.is_closing());
        let midway = drawer.progress();
        assert!(midway < 1.0, "应当已经开始往回滑");
        drawer.open();
        assert!(!drawer.is_closing(), "折返之后不再算收起");
        run(&mut drawer, &mut clock, 1);
        assert!(
            drawer.progress() > midway - 0.1,
            "折返这一帧最多是惯性下探一点，不该跳回 0"
        );
        run(&mut drawer, &mut clock, 10);
        assert!(
            drawer.progress() > midway,
            "折返之后要顺着原路重新涨回去"
        );
        run(&mut drawer, &mut clock, 60);
        assert_eq!(drawer.progress(), 1.0);
    }
}
