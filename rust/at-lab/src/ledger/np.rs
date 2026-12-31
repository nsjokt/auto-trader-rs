//! Random numbers and sums that give the same values as numpy — the registered verdict is fixed by default_rng(seed), and other random numbers would not give the same p and the same lower bound. Tests compare with values numpy gave.

/// default_rng(seed) = PCG64 (XSL-RR 128/64) + SeedSequence. Only seeds that fit 32 bits.
pub struct Rng { state: u128, inc: u128, half: Option<u32> }
const MUL: u128 = (2549297995355413924 << 64) + 4865540595714422341;
impl Rng {
    pub fn new(seed: u32) -> Rng {
        let mut k: u32 = 0x43b0_d7e5;
        let mut hash = |v: u32| { let v = v ^ k; k = k.wrapping_mul(0x931e_8875); let v = v.wrapping_mul(k); v ^ v >> 16 };
        let mut pool = [seed, 0, 0, 0].map(&mut hash);
        for s in 0..4 { for d in 0..4 { if s != d { let r = 0xca01_f9ddu32.wrapping_mul(pool[d]).wrapping_sub(0x4973_f715u32.wrapping_mul(hash(pool[s]))); pool[d] = r ^ r >> 16 } } }
        let mut k: u32 = 0x8b51_f9dd;
        let w: [u32; 8] = std::array::from_fn(|i| { let v = pool[i % 4] ^ k; k = k.wrapping_mul(0x58f3_8ded); let v = v.wrapping_mul(k); v ^ v >> 16 });
        let u = |i: usize| (w[i] as u128) | (w[i + 1] as u128) << 32;
        let mut r = Rng { state: 0, inc: (u(4) << 64 | u(6)) << 1 | 1, half: None };
        r.step();
        r.state = r.state.wrapping_add(u(0) << 64 | u(2));
        r.step();
        r
    }
    fn step(&mut self) { self.state = self.state.wrapping_mul(MUL).wrapping_add(self.inc) }
    /// Uses one 64-bit value as its lower half, then its upper half.
    fn u32(&mut self) -> u32 {
        if let Some(x) = self.half.take() { return x }
        self.step();
        let x = ((self.state >> 64) as u64 ^ self.state as u64).rotate_right((self.state >> 122) as u32);
        self.half = Some((x >> 32) as u32);
        x as u32
    }
    /// One of 0..n (Lemire). With n = 1 no random number is used.
    pub fn below(&mut self, n: u32) -> usize {
        if n <= 1 { return 0 }
        let mut m = self.u32() as u64 * n as u64;
        while (m as u32) < n.wrapping_neg() % n { m = self.u32() as u64 * n as u64 }
        (m >> 32) as usize
    }
    /// permutation(v): shuffling does not use Lemire but masks the bits and draws again when over (random_interval).
    pub fn shuffled(&mut self, v: &[f64]) -> Vec<f64> {
        let mut v = v.to_vec();
        for i in (1..v.len()).rev() {
            let mask = u32::MAX >> (i as u32).leading_zeros();
            let j = loop { let x = (self.u32() & mask) as usize; if x <= i { break x } };
            v.swap(i, j);
        }
        v
    }
}

/// The random numbers of proposal A (registration §3.1, 3).
pub struct SplitMix64(pub u64);
impl SplitMix64 {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (self.0 ^ self.0 >> 30).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ z >> 27).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ z >> 31
    }
}

/// np.sum: adds in halves. Equal values are compared in places ('shifted profit ≥ real'), so it matches to the last digit.
pub fn sum(v: &[f64]) -> f64 {
    let n = v.len();
    if n < 8 { return v.iter().sum() }
    if n > 128 { let h = n / 2 - n / 2 % 8; return sum(&v[..h]) + sum(&v[h..]) }
    let mut r: [f64; 8] = std::array::from_fn(|i| v[i]);
    let whole = v.chunks_exact(8);
    let rest = whole.remainder();
    for c in whole.skip(1) { for (a, x) in r.iter_mut().zip(c) { *a += x } }
    rest.iter().fold(((r[0] + r[1]) + (r[2] + r[3])) + ((r[4] + r[5]) + (r[6] + r[7])), |a, x| a + x)
}
/// Mean and median of an empty list are None.
pub fn mean(v: &[f64]) -> Option<f64> { (!v.is_empty()).then(|| sum(v) / v.len() as f64) }
fn sorted(v: &[f64]) -> Vec<f64> { let mut v = v.to_vec(); v.sort_by(f64::total_cmp); v }
pub fn median(v: &[f64]) -> Option<f64> { let (n, v) = (v.len(), sorted(v)); (n > 0).then(|| (v[(n - 1) / 2] + v[n / 2]) / 2.0) }
/// np.percentile(v, p)
pub fn percentile(v: &[f64], p: f64) -> f64 {
    let v = sorted(v);
    let at = (v.len() - 1) as f64 * (p / 100.0);
    let (a, b, t) = (v[at as usize], v[at.ceil() as usize], at.fract());
    if t >= 0.5 { b - (b - a) * (1.0 - t) } else { a + (b - a) * t }
}
/// Deepest trough of the running profit (USD, negative). Start = 0.
pub fn mdd(pnl: &[f64]) -> f64 {
    let (mut eq, mut peak, mut low) = (0.0f64, 0.0f64, 0.0f64);
    for x in pnl { eq += x; peak = peak.max(eq); low = low.min(eq - peak) }
    low
}
