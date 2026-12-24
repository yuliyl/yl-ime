//! 一块朴素的内存位图，加上三个真正需要的图元：圆角矩形、实心三角形与字形覆盖度。
//!
//! 颜色统一用预乘 ARGB（0xAARRGGBB），这样叠加只需要一次乘加，
//! 也正好是 wl_shm 上 Argb8888 期望的字节序。

pub struct Bitmap {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u32>,
}

impl Bitmap {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            pixels: vec![0; (width as usize) * (height as usize)],
        }
    }

    pub fn fill(&mut self, color: u32) {
        self.pixels.fill(color);
    }

    /// 把整块内容平移 `(dx, dy)` 像素，返回同尺寸的新位图。
    ///
    /// 抽屉进出场时内容沿滑动轴整体平移，移出边界的部分直接裁掉：表面尺寸
    /// 不变，裁切由位图边界自然完成，和状态栏抽屉一个做法。
    pub fn shifted(&self, dx: i32, dy: i32) -> Bitmap {
        if dx == 0 && dy == 0 {
            return Self {
                width: self.width,
                height: self.height,
                pixels: self.pixels.clone(),
            };
        }
        let mut out = Self::new(self.width, self.height);
        let width = self.width as i32;
        let height = self.height as i32;
        for y in 0..height {
            let sy = y - dy;
            if sy < 0 || sy >= height {
                continue;
            }
            for x in 0..width {
                let sx = x - dx;
                if sx < 0 || sx >= width {
                    continue;
                }
                out.pixels[(y * width + x) as usize] = self.pixels[(sy * width + sx) as usize];
            }
        }
        out
    }

    /// 预乘混合一个像素，`coverage` 是 0..=1 的边缘覆盖率。
    #[inline]
    pub fn blend(&mut self, x: i32, y: i32, color: u32, coverage: f32) {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return;
        }
        let coverage = coverage.clamp(0.0, 1.0);
        if coverage <= 0.0 {
            return;
        }
        let dst = &mut self.pixels[(y as usize) * (self.width as usize) + (x as usize)];
        let src = Color::scale(color, coverage);
        let keep = 1.0 - Color::alpha(src);
        let mixed = Color::premul_add(src, Color::scale(*dst, keep));
        *dst = mixed;
    }

    /// 抗锯齿圆角矩形：用圆角矩形的有符号距离场算覆盖率，边缘干净且无额外缓冲。
    pub fn fill_round_rect(
        &mut self,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        radius: f32,
        color: u32,
    ) {
        if width <= 0.0 || height <= 0.0 {
            return;
        }
        let radius = radius.max(0.0).min(width / 2.0).min(height / 2.0);
        let cx = x + width / 2.0;
        let cy = y + height / 2.0;
        let half_w = width / 2.0;
        let half_h = height / 2.0;

        let left = (x - 1.0).floor() as i32;
        let top = (y - 1.0).floor() as i32;
        let right = (x + width + 1.0).ceil() as i32;
        let bottom = (y + height + 1.0).ceil() as i32;

        for py in top..bottom {
            for px in left..right {
                let sample_x = px as f32 + 0.5;
                let sample_y = py as f32 + 0.5;
                let distance =
                    rounded_rect_distance(sample_x - cx, sample_y - cy, half_w, half_h, radius);
                self.blend(px, py, color, 0.5 - distance);
            }
        }
    }

    pub fn fill_rect(&mut self, x: f32, y: f32, width: f32, height: f32, color: u32) {
        self.fill_round_rect(x, y, width, height, 0.0, color);
    }

    /// 贴着左边缘的强调条，上下撑满整条面板。
    ///
    /// 形状是「细条 ∩ 面板圆角」：直接画一条满高的细条，左上左下两个圆角处
    /// 会戳到面板外面；裁一刀就自然顺着圆角收进去，和 Win11 候选窗那条线一样。
    pub fn fill_left_stripe(&mut self, bar: f32, radius: f32, color: u32) {
        if bar <= 0.0 {
            return;
        }
        let height = self.height as f32;
        let width = self.width as f32;
        let bar = bar.min(width);
        let radius = radius.max(0.0).min(height / 2.0).min(width / 2.0);
        let bar_half = bar / 2.0;
        let center_y = height / 2.0;
        let right = (bar + 1.0).ceil() as i32;
        let bottom = (height + 1.0).ceil() as i32;
        for py in -1..bottom {
            for px in -1..right {
                let sample_x = px as f32 + 0.5;
                let sample_y = py as f32 + 0.5;
                // 细条自身从 x=0 起、方角，面板整块就是这张位图。
                let bar_distance = rounded_rect_distance(
                    sample_x - bar_half,
                    sample_y - center_y,
                    bar_half,
                    height / 2.0,
                    0.0,
                );
                let panel_distance = rounded_rect_distance(
                    sample_x - width / 2.0,
                    sample_y - center_y,
                    width / 2.0,
                    height / 2.0,
                    radius,
                );
                self.blend(px, py, color, 0.5 - bar_distance.max(panel_distance));
            }
        }
    }

    /// 实心三角形，三个顶点顺时针、逆时针给都行。
    ///
    /// 每个像素用 4×4 子采样算覆盖率：候选窗尾部那对小箭头只有几像素宽，
    /// 不做子采样的话斜边会一路台阶。
    pub fn fill_triangle(
        &mut self,
        a: (f32, f32),
        b: (f32, f32),
        c: (f32, f32),
        color: u32,
    ) {
        const SUB: i32 = 4;
        let left = a.0.min(b.0).min(c.0).floor() as i32;
        let top = a.1.min(b.1).min(c.1).floor() as i32;
        let right = a.0.max(b.0).max(c.0).ceil() as i32;
        let bottom = a.1.max(b.1).max(c.1).ceil() as i32;
        let total = (SUB * SUB) as f32;

        for py in top..bottom {
            for px in left..right {
                let mut hits = 0;
                for sy in 0..SUB {
                    for sx in 0..SUB {
                        let x = px as f32 + (sx as f32 + 0.5) / SUB as f32;
                        let y = py as f32 + (sy as f32 + 0.5) / SUB as f32;
                        if in_triangle(x, y, a, b, c) {
                            hits += 1;
                        }
                    }
                }
                if hits > 0 {
                    self.blend(px, py, color, hits as f32 / total);
                }
            }
        }
    }

    /// 画一段覆盖度字形，`baseline` 是基线所在的像素行。
    #[allow(clippy::too_many_arguments)]
    pub fn draw_glyph(
        &mut self,
        x: f32,
        baseline: f32,
        width: u32,
        height: u32,
        offset_x: i32,
        offset_y: i32,
        coverage: &[f32],
        color: u32,
    ) {
        let origin_x = x.round() as i32 + offset_x;
        let origin_y = baseline.round() as i32 + offset_y;
        for row in 0..height {
            for col in 0..width {
                let cov = coverage[(row * width + col) as usize];
                if cov > 0.0 {
                    self.blend(origin_x + col as i32, origin_y + row as i32, color, cov);
                }
            }
        }
    }
}

/// 点是否落在三角形里（含边界）：三条边的叉积同号即可。
fn in_triangle(x: f32, y: f32, a: (f32, f32), b: (f32, f32), c: (f32, f32)) -> bool {
    let cross = |p: (f32, f32), q: (f32, f32)| (q.0 - p.0) * (y - p.1) - (q.1 - p.1) * (x - p.0);
    let d1 = cross(a, b);
    let d2 = cross(b, c);
    let d3 = cross(c, a);
    let negative = d1 < 0.0 || d2 < 0.0 || d3 < 0.0;
    let positive = d1 > 0.0 || d2 > 0.0 || d3 > 0.0;
    !(negative && positive)
}

fn rounded_rect_distance(dx: f32, dy: f32, half_w: f32, half_h: f32, radius: f32) -> f32 {
    let qx = dx.abs() - (half_w - radius);
    let qy = dy.abs() - (half_h - radius);
    let outside = qx.max(0.0).hypot(qy.max(0.0));
    outside + qx.max(qy).min(0.0) - radius
}

pub struct Color;

impl Color {
    pub const TRANSPARENT: u32 = 0;

    pub fn from_rgba(r: u8, g: u8, b: u8, a: u8) -> u32 {
        let a = a as u32;
        let r = r as u32 * a / 255;
        let g = g as u32 * a / 255;
        let b = b as u32 * a / 255;
        (a << 24) | (r << 16) | (g << 8) | b
    }

    #[inline]
    pub fn alpha(color: u32) -> f32 {
        ((color >> 24) & 0xff) as f32 / 255.0
    }

    #[inline]
    pub fn scale(color: u32, factor: f32) -> u32 {
        let factor = factor.clamp(0.0, 1.0);
        let a = ((color >> 24) & 0xff) as f32 * factor;
        let r = ((color >> 16) & 0xff) as f32 * factor;
        let g = ((color >> 8) & 0xff) as f32 * factor;
        let b = (color & 0xff) as f32 * factor;
        ((a as u32) << 24) | ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
    }

    #[inline]
    fn premul_add(a: u32, b: u32) -> u32 {
        let ar = (a >> 16) & 0xff;
        let ag = (a >> 8) & 0xff;
        let ab = a & 0xff;
        let aa = (a >> 24) & 0xff;
        let br = (b >> 16) & 0xff;
        let bg = (b >> 8) & 0xff;
        let bb = b & 0xff;
        let ba = (b >> 24) & 0xff;
        let ra = (aa + ba).min(255);
        let rr = (ar + br).min(255);
        let rg = (ag + bg).min(255);
        let rb = (ab + bb).min(255);
        (ra << 24) | (rr << 16) | (rg << 8) | rb
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opaque_fill_sets_every_pixel() {
        let mut bitmap = Bitmap::new(4, 3);
        bitmap.fill(Color::from_rgba(10, 20, 30, 255));
        assert_eq!(bitmap.pixels.len(), 12);
        assert!(bitmap.pixels.iter().all(|p| *p == 0xff0a141e));
    }

    /// 强调条贴左边框、上下撑满，但两个圆角处不该戳出面板。
    #[test]
    fn left_stripe_hugs_the_edge_within_rounded_corners() {
        let mut bitmap = Bitmap::new(40, 32);
        bitmap.fill_left_stripe(4.0, 10.0, Color::from_rgba(255, 255, 255, 255));
        // 左边第一列在中段必须实心。
        let middle = 16 * 40;
        assert_eq!(bitmap.pixels[middle], 0xffffffff, "贴边处应画实");
        // 竖条宽度之外不该被染上。
        assert_eq!(bitmap.pixels[middle + 6], 0, "只占前四列");
        // 左上角在圆角外面，保持透明。
        assert_eq!(bitmap.pixels[0], 0, "圆角外不该有像素");
        // 上下撑满：越过分隔线所在的中段，靠近底边仍有着色。
        let near_bottom = 24 * 40;
        assert_ne!(bitmap.pixels[near_bottom], 0, "应一直撑到底边附近");
    }

    #[test]
    fn rounding_rect_keeps_center_opaque_and_corner_clear() {
        let mut bitmap = Bitmap::new(20, 20);
        bitmap.fill_round_rect(
            0.0,
            0.0,
            20.0,
            20.0,
            6.0,
            Color::from_rgba(255, 255, 255, 255),
        );
        assert_eq!(bitmap.pixels[10 * 20 + 10], 0xffffffff);
        assert_eq!(bitmap.pixels[0], 0);
    }

    #[test]
    fn scaling_zero_clears() {
        assert_eq!(Color::scale(0xff102030, 0.0), 0);
    }

    /// 平移只搬内容，尺寸不变，移出边界的那部分被裁掉、不会绕回来。
    #[test]
    fn shifting_keeps_size_and_clips() {
        let mut bitmap = Bitmap::new(4, 4);
        bitmap.pixels[0] = 0xff112233;
        let shifted = bitmap.shifted(1, 1);
        assert_eq!((shifted.width, shifted.height), (4, 4));
        assert_eq!(shifted.pixels[4 + 1], 0xff112233);
        assert_eq!(shifted.pixels[0], 0);
        let out = bitmap.shifted(-1, 0);
        assert!(out.pixels.iter().all(|p| *p == 0), "推出边界的像素应当消失");
    }
}
