//! numpy 와 같은 수를 내는 난수와 합 — 등록된 판정이 default_rng(씨앗)으로 정해져 있어, 다른 난수로는 같은 p·같은 하한이 나오지 않는다. 시험이 numpy 가 낸 수와 견준다.

/// default_rng(씨앗) = PCG64(XSL-RR 128/64) + SeedSequence. 씨앗은 32비트 안의 수만.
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
    /// 64비트 하나를 아래 반, 위 반으로 나눠 쓴다.
    fn u32(&mut self) -> u32 {
        if let Some(x) = self.half.take() { return x }
        self.step();
        let x = ((self.state >> 64) as u64 ^ self.state as u64).rotate_right((self.state >> 122) as u32);
        self.half = Some((x >> 32) as u32);
        x as u32
    }
    /// 0..n 가운데 하나(Lemire). n 이 1 이면 난수를 쓰지 않는다.
    pub fn below(&mut self, n: u32) -> usize {
        if n <= 1 { return 0 }
        let mut m = self.u32() as u64 * n as u64;
        while (m as u32) < n.wrapping_neg() % n { m = self.u32() as u64 * n as u64 }
        (m >> 32) as usize
    }
    /// permutation(v): 섞을 때는 Lemire 가 아니라 비트를 가려 넘치면 다시 뽑는다(random_interval).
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

/// 안건 A 의 난수(등록 §3.1 의 3).
pub struct SplitMix64(pub u64);
impl SplitMix64 {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (self.0 ^ self.0 >> 30).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ z >> 27).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ z >> 31
    }
}

/// np.sum: 둘로 나눠 더한다. '이동 손익 ≥ 실제' 처럼 같은 값을 견주는 곳이 있어 끝자리까지 맞춘다.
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
/// 빈 목록의 평균·중앙값은 없음.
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
/// 누적 손익의 가장 깊은 골(USD, 음수). 시작 = 0.
pub fn mdd(pnl: &[f64]) -> f64 {
    let (mut eq, mut peak, mut low) = (0.0f64, 0.0f64, 0.0f64);
    for x in pnl { eq += x; peak = peak.max(eq); low = low.min(eq - peak) }
    low
}
