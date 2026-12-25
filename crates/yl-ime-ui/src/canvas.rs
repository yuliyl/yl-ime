//! 内存位图与绘制所需的图元：圆角矩形、实心三角形、字形覆盖度。
//!
//! 颜色用预乘 ARGB（0xAARRGGBB）：叠加只需一次乘加，也正是 wl_shm 上
//! Argb8888 期望的字节序。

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
    /// 移出边界的部分直接裁掉：表面尺寸不变，裁切由位图边界完成。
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
        // 不透明色在覆盖率满格时结果就是它本身，省掉混合的乘加。
        if coverage >= 1.0 && color >> 24 == 0xff {
            *dst = color;
            return;
        }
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
        let flat_w = width / 2.0 - radius;
        let flat_h = height / 2.0 - radius;

        let left = (x - 1.0).floor() as i32;
        let top = (y - 1.0).floor() as i32;
        let right = (x + width + 1.0).ceil() as i32;
        let bottom = (y + height + 1.0).ceil() as i32;
        for py in top..bottom {
            let qy = (py as f32 + 0.5 - cy).abs() - flat_h;
            for px in left..right {
                let qx = (px as f32 + 0.5 - cx).abs() - flat_w;
                self.blend(px, py, color, rounded_coverage(qx, qy, radius));
            }
        }
    }

    /// 按圆角矩形擦除，边缘按覆盖率衰减；用于先铺描边再抠掉内圈。
    pub fn clear_round_rect(&mut self, x: f32, y: f32, width: f32, height: f32, radius: f32) {
        if width <= 0.0 || height <= 0.0 {
            return;
        }
        let radius = radius.max(0.0).min(width / 2.0).min(height / 2.0);
        let cx = x + width / 2.0;
        let cy = y + height / 2.0;
        let flat_w = width / 2.0 - radius;
        let flat_h = height / 2.0 - radius;

        let left = (x - 1.0).floor() as i32;
        let top = (y - 1.0).floor() as i32;
        let right = (x + width + 1.0).ceil() as i32;
        let bottom = (y + height + 1.0).ceil() as i32;
        for py in top.max(0)..bottom.min(self.height as i32) {
            let qy = (py as f32 + 0.5 - cy).abs() - flat_h;
            for px in left.max(0)..right.min(self.width as i32) {
                let qx = (px as f32 + 0.5 - cx).abs() - flat_w;
                let coverage = rounded_coverage(qx, qy, radius).clamp(0.0, 1.0);
                if coverage <= 0.0 {
                    continue;
                }
                let index = py as usize * self.width as usize + px as usize;
                self.pixels[index] = Color::scale(self.pixels[index], 1.0 - coverage);
            }
        }
    }

    pub fn fill_rect(&mut self, x: f32, y: f32, width: f32, height: f32, color: u32) {
        self.fill_round_rect(x, y, width, height, 0.0, color);
    }

    /// 贴着左边缘的强调条，上下撑满整条面板。
    ///
    /// 形状取「细条 ∩ 面板圆角」：满高细条会在面板两个圆角处戳到外面，
    /// 按面板圆角裁切才能顺着边缘收进去。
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

    /// 实心三角形，顶点顺序不限。
    ///
    /// 每像素 4×4 子采样：尾部箭头只有几像素宽，否则斜边会出台阶。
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

    /// 凸四边形，每像素 4×4 子采样；顶点按环绕顺序给出。
    pub fn fill_quad(&mut self, points: [(f32, f32); 4], color: u32) {
        const SUB: i32 = 4;
        let total = (SUB * SUB) as f32;
        let left = points.iter().fold(f32::INFINITY, |acc, p| acc.min(p.0)).floor() as i32;
        let top = points.iter().fold(f32::INFINITY, |acc, p| acc.min(p.1)).floor() as i32;
        let right = points.iter().fold(f32::NEG_INFINITY, |acc, p| acc.max(p.0)).ceil() as i32;
        let bottom = points.iter().fold(f32::NEG_INFINITY, |acc, p| acc.max(p.1)).ceil() as i32;
        for py in top..bottom {
            for px in left..right {
                let mut hits = 0;
                for sy in 0..SUB {
                    for sx in 0..SUB {
                        let x = px as f32 + (sx as f32 + 0.5) / SUB as f32;
                        let y = py as f32 + (sy as f32 + 0.5) / SUB as f32;
                        if in_quad(x, y, &points) {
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

/// 点是否落在凸四边形里（含边界）：相对四条边的叉积同号即可。
fn in_quad(x: f32, y: f32, points: &[(f32, f32); 4]) -> bool {
    let mut negative = false;
    let mut positive = false;
    for index in 0..4 {
        let a = points[index];
        let b = points[(index + 1) % 4];
        let cross = (b.0 - a.0) * (y - a.1) - (b.1 - a.1) * (x - a.0);
        negative |= cross < 0.0;
        positive |= cross > 0.0;
    }
    !(negative && positive)
}

/// 圆角矩形边缘覆盖率；`qx`、`qy` 是像素中心相对「内缩半径后的矩形」的偏移。
fn rounded_coverage(qx: f32, qy: f32, radius: f32) -> f32 {
    // 只有圆角那一小块要开方，直边与内部走一维距离。
    let distance = match (qx > 0.0, qy > 0.0) {
        (true, true) => qx.hypot(qy) - radius,
        (true, false) => qx - radius,
        (false, true) => qy - radius,
        (false, false) => qx.max(qy) - radius,
    };
    0.5 - distance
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

    /// 强调条贴左边框撑满，圆角处不越出面板。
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

    /// 平移只搬内容：尺寸不变，移出边界的像素被裁掉。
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

    /// 先铺描边再抠内圈：中心清空，边缘留一圈。
    #[test]
    fn clear_round_rect_keeps_the_ring() {
        let mut bitmap = Bitmap::new(20, 20);
        bitmap.fill_round_rect(
            0.0,
            0.0,
            20.0,
            20.0,
            6.0,
            Color::from_rgba(255, 255, 255, 255),
        );
        bitmap.clear_round_rect(1.0, 1.0, 18.0, 18.0, 5.0);
        assert_eq!(bitmap.pixels[10 * 20 + 10], 0, "内圈应被擦干净");
        assert_eq!(bitmap.pixels[20 + 10], 0, "紧贴描边内侧也要擦掉");
        assert_ne!(bitmap.pixels[10], 0, "外圈描边应保留");
    }
}
