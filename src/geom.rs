//! Hình học: affine 2D, hình chữ nhật, vùng chọn (chữ nhật hoặc lasso).

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine {
    // x' = a*x + c*y + e ; y' = b*x + d*y + f   (giống ma trận PDF [a b c d e f])
    pub a: f32,
    pub b: f32,
    pub c: f32,
    pub d: f32,
    pub e: f32,
    pub f: f32,
}

impl Affine {
    pub const IDENTITY: Affine = Affine {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        e: 0.0,
        f: 0.0,
    };

    pub fn new(a: f32, b: f32, c: f32, d: f32, e: f32, f: f32) -> Self {
        Self { a, b, c, d, e, f }
    }
    pub fn translate(dx: f32, dy: f32) -> Self {
        Self::new(1.0, 0.0, 0.0, 1.0, dx, dy)
    }
    pub fn scale_about(sx: f32, sy: f32, cx: f32, cy: f32) -> Self {
        Self::new(sx, 0.0, 0.0, sy, cx - sx * cx, cy - sy * cy)
    }
    pub fn rotate_about(deg: f32, cx: f32, cy: f32) -> Self {
        let (s, c) = deg.to_radians().sin_cos();
        // xoay ngược chiều kim đồng hồ quanh (cx, cy)
        Self::new(c, s, -s, c, cx - c * cx + s * cy, cy - s * cx - c * cy)
    }
    pub fn apply(&self, x: f32, y: f32) -> (f32, f32) {
        (
            self.a * x + self.c * y + self.e,
            self.b * x + self.d * y + self.f,
        )
    }
    /// self rồi tới other  (p -> other(self(p)))
    pub fn then(&self, o: &Affine) -> Affine {
        Affine {
            a: o.a * self.a + o.c * self.b,
            b: o.b * self.a + o.d * self.b,
            c: o.a * self.c + o.c * self.d,
            d: o.b * self.c + o.d * self.d,
            e: o.a * self.e + o.c * self.f + o.e,
            f: o.b * self.e + o.d * self.f + o.f,
        }
    }
    pub fn invert(&self) -> Affine {
        let det = self.a * self.d - self.b * self.c;
        let det = if det.abs() < 1e-12 { 1e-12 } else { det };
        let a = self.d / det;
        let b = -self.b / det;
        let c = -self.c / det;
        let d = self.a / det;
        let e = -(a * self.e + c * self.f);
        let f = -(b * self.e + d * self.f);
        Affine { a, b, c, d, e, f }
    }
}

/// Hình chữ nhật trục thẳng, min/max.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct R {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl R {
    pub fn from_points(p: &[(f32, f32)]) -> R {
        let mut r = R {
            x0: f32::MAX,
            y0: f32::MAX,
            x1: f32::MIN,
            y1: f32::MIN,
        };
        for &(x, y) in p {
            r.x0 = r.x0.min(x);
            r.y0 = r.y0.min(y);
            r.x1 = r.x1.max(x);
            r.y1 = r.y1.max(y);
        }
        r
    }
    pub fn w(&self) -> f32 {
        self.x1 - self.x0
    }
    pub fn h(&self) -> f32 {
        self.y1 - self.y0
    }
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x0 && x <= self.x1 && y >= self.y0 && y <= self.y1
    }
    pub fn overlaps(&self, o: &R) -> bool {
        self.x0 < o.x1 && o.x0 < self.x1 && self.y0 < o.y1 && o.y0 < self.y1
    }
    pub fn inside(&self, o: &R) -> bool {
        self.x0 >= o.x0 && self.x1 <= o.x1 && self.y0 >= o.y0 && self.y1 <= o.y1
    }
    pub fn corners(&self) -> [(f32, f32); 4] {
        [
            (self.x0, self.y0),
            (self.x1, self.y0),
            (self.x1, self.y1),
            (self.x0, self.y1),
        ]
    }
    pub fn transform(&self, m: &Affine) -> R {
        let c = self.corners().map(|(x, y)| m.apply(x, y));
        R::from_points(&c)
    }
}

/// Vùng chọn trên trang, toạ độ trang PDF (point, gốc dưới-trái).
#[derive(Clone, Debug)]
pub enum Region {
    Rect(R),
    Poly(Vec<(f32, f32)>),
}

impl Region {
    pub fn bbox(&self) -> R {
        match self {
            Region::Rect(r) => *r,
            Region::Poly(p) => R::from_points(p),
        }
    }
    pub fn contains(&self, x: f32, y: f32) -> bool {
        match self {
            Region::Rect(r) => r.contains(x, y),
            Region::Poly(p) => point_in_poly(p, x, y),
        }
    }
    pub fn is_valid(&self) -> bool {
        let b = self.bbox();
        b.w() > 1.0 && b.h() > 1.0 && matches!(self, Region::Rect(_) | Region::Poly(_))
    }
}

pub fn point_in_poly(p: &[(f32, f32)], x: f32, y: f32) -> bool {
    let mut inside = false;
    let n = p.len();
    if n < 3 {
        return false;
    }
    let mut j = n - 1;
    for i in 0..n {
        let (xi, yi) = p[i];
        let (xj, yj) = p[j];
        if (yi > y) != (yj > y) && x < (xj - xi) * (y - yi) / (yj - yi) + xi {
            inside = !inside;
        }
        j = i;
    }
    inside
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn invert_roundtrip() {
        let m = Affine::new(2.0, 0.3, -0.5, 1.5, 10.0, -4.0);
        let (x, y) = m.apply(3.0, 7.0);
        let (x2, y2) = m.invert().apply(x, y);
        assert!((x2 - 3.0).abs() < 1e-4 && (y2 - 7.0).abs() < 1e-4);
        let t = m.then(&m.invert());
        assert!((t.a - 1.0).abs() < 1e-4 && t.e.abs() < 1e-3);
    }
}
