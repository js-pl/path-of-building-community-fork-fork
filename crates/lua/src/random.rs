//! LuaJIT's `math.random`, as a state never seeded gives it
//! (`lj_prng.c`, `lj_lib_math.c`): a Tausworthe generator with period
//! 2^223.

/// A generator's state
#[derive(Clone, Debug)]
pub struct Random([u64; 4]);

/// `k`, `q` and `s` of the four parts
const PARTS: [(u32, u32, u32); 4] = [(63, 31, 18), (58, 19, 28), (55, 24, 7), (47, 21, 8)];

impl Default for Random {
    /// `random_seed(rs, 0.0)`
    fn default() -> Self {
        let mut d = 0.0f64;
        let mut r = Random(PARTS.map(|(k, _, _)| {
            d = d * std::f64::consts::PI + std::f64::consts::E;
            let (u, m) = (d.to_bits(), 1u64 << (64 - k));
            if u < m { u + m } else { u }
        }));
        for _ in 0..10 {
            r.next();
        }
        r
    }
}

impl Random {
    fn next(&mut self) -> u64 {
        let mut r = 0;
        for (u, (k, q, s)) in self.0.iter_mut().zip(PARTS) {
            let z = *u;
            *u = (((z << q) ^ z) >> (k - s)) ^ ((z & (u64::MAX << (64 - k))) << s);
            r ^= *u;
        }
        r
    }

    /// `math.random(from, to)`
    pub fn range(&mut self, from: usize, to: usize) -> usize {
        let bits = (self.next() & 0x000f_ffff_ffff_ffff) | 0x3ff0_0000_0000_0000;
        let d = f64::from_bits(bits) - 1.0;
        (d * (to as f64 - from as f64 + 1.0)).floor() as usize + from
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn as_luajit_unseeded() {
        // for i = 1, 8 do io.write(math.random(2, 17), " ") end
        let mut r = super::Random::default();
        let got: Vec<usize> = (0..8).map(|_| r.range(2, 17)).collect();
        assert_eq!(got, [14, 13, 11, 14, 3, 12, 7, 13]);
    }
}
