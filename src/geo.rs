//! Small 2D geometry helpers. World coordinates are metres: x east, y north.

use std::ops::{Add, AddAssign, Mul, Neg, Sub};

pub const NM: f32 = 1852.0;
pub const KT: f32 = 0.514_444;
pub const FT: f32 = 0.3048;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct P {
    pub x: f32,
    pub y: f32,
}

impl P {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
    pub fn len(self) -> f32 {
        self.x.hypot(self.y)
    }
    pub fn dist(self, o: P) -> f32 {
        (self - o).len()
    }
    pub fn dot(self, o: P) -> f32 {
        self.x * o.x + self.y * o.y
    }
    pub fn norm(self) -> P {
        let l = self.len();
        if l > 1e-6 { self * (1.0 / l) } else { P::default() }
    }
    /// Unit vector pointing along a compass heading (degrees, 0 = north, 90 = east).
    pub fn from_heading(deg: f32) -> P {
        let r = deg.to_radians();
        P::new(r.sin(), r.cos())
    }
    /// Compass heading of this vector in degrees [0, 360).
    pub fn heading(self) -> f32 {
        norm_deg(self.x.atan2(self.y).to_degrees())
    }
}

impl Add for P {
    type Output = P;
    fn add(self, o: P) -> P {
        P::new(self.x + o.x, self.y + o.y)
    }
}
impl AddAssign for P {
    fn add_assign(&mut self, o: P) {
        self.x += o.x;
        self.y += o.y;
    }
}
impl Sub for P {
    type Output = P;
    fn sub(self, o: P) -> P {
        P::new(self.x - o.x, self.y - o.y)
    }
}
impl Mul<f32> for P {
    type Output = P;
    fn mul(self, k: f32) -> P {
        P::new(self.x * k, self.y * k)
    }
}
impl Neg for P {
    type Output = P;
    fn neg(self) -> P {
        P::new(-self.x, -self.y)
    }
}

pub fn norm_deg(a: f32) -> f32 {
    a.rem_euclid(360.0)
}

/// Signed difference `to - from` in degrees, in (-180, 180].
pub fn angle_diff(from: f32, to: f32) -> f32 {
    let d = norm_deg(to - from);
    if d > 180.0 { d - 360.0 } else { d }
}

/// Turn `from` toward `to` by at most `max_step` degrees.
pub fn turn_toward(from: f32, to: f32, max_step: f32) -> f32 {
    let d = angle_diff(from, to);
    if d.abs() <= max_step { norm_deg(to) } else { norm_deg(from + max_step * d.signum()) }
}

/// Tiny deterministic xorshift RNG, so the core has no external dependencies.
#[derive(Clone, Debug)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed.max(1).wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    /// Uniform in [0, 1).
    pub fn f32(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / (1u64 << 24) as f32
    }
    pub fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.f32()
    }
    pub fn below(&mut self, n: usize) -> usize {
        (self.next_u64() % n.max(1) as u64) as usize
    }
    pub fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len())]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headings() {
        assert!((P::new(1.0, 0.0).heading() - 90.0).abs() < 1e-3);
        assert!((P::new(0.0, -1.0).heading() - 180.0).abs() < 1e-3);
        assert!((angle_diff(350.0, 10.0) - 20.0).abs() < 1e-3);
        assert!((turn_toward(350.0, 10.0, 5.0) - 355.0).abs() < 1e-3);
    }
}
