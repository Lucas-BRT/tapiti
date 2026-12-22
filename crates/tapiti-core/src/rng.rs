//! Mulberry32: a small, fast, seedable generator, so a seed means the same stream on every platform (native and WebAssembly).

pub(crate) trait Rand {
    fn next(&mut self) -> f64;
    fn range(&mut self, min: f64, max: f64) -> f64 {
        min + self.next() * (max - min)
    }
}

#[derive(Debug)]
pub(crate) struct Mulberry(pub(crate) u32);

impl Rand for Mulberry {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x6d2b_79f5);
        let a = self.0;
        let mut t = a;
        t = (t ^ (t >> 15)).wrapping_mul(t | 1);
        t ^= t.wrapping_add((t ^ (t >> 7)).wrapping_mul(t | 0x3d));
        f64::from(t ^ (t >> 14)) / 4_294_967_296.0
    }
}

/// A source that always answers the same value (the star's fallback fit).
#[derive(Debug)]
pub(crate) struct Const(pub(crate) f64);

impl Rand for Const {
    fn next(&mut self) -> f64 {
        self.0
    }
}
