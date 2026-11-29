//! Quality attenuation (ΔQ), in the ΔQSD sense.
//!
//! A ΔQ is an improper distribution of delay. Its CDF is the probability of having completed
//! successfully by a given time, and that CDF tends to a limit ≤ 1. The missing mass is the
//! probability that the outcome never completes (it is lost, or it fails in a way that produces no
//! observation). This module is the discrete form of that model:
//!
//! * **Sequential composition** ([`DeltaQ::seq`]) is convolution. Success masses multiply, so failure
//!   compounds: a chain completes only when every step does.
//! * **First-to-finish** ([`DeltaQ::first`], also written `race`) of independent alternatives has
//!   CDF `1 − ∏(1 − CDFᵢ)`. It fails only when every alternative fails.
//! * **All-to-finish** ([`DeltaQ::all`]) of independent branches has CDF `∏ CDFᵢ`. It fails when any
//!   branch fails.
//! * **Probabilistic choice** ([`DeltaQ::mix`]) is the mixture `Σ pᵢ · CDFᵢ`. Weights are normalized
//!   so that they sum to 1.
//!
//! [`DeltaQ::better_than`] is the ΔQ partial order: `a` is better than `b` when `a`'s CDF is at least
//! `b`'s at every grid point and in the limit (the success mass). Equality counts, so the order is
//! reflexive. A timeliness requirement such as "95% by 200, and failure at most 1%" is itself a ΔQ,
//! the weakest one that still expresses the bound; the system meets it when the system's ΔQ is better.
//!
//! # Discretisation
//!
//! The distribution sits on a uniform grid `t = 0, dt, 2·dt, …, (n−1)·dt`. `pmf[i]` is the
//! probability of completing at time `i·dt`. Two further atoms are stored explicitly:
//!
//! * `tail` — success with a delay strictly after the last grid point (the horizon);
//! * `fail` — the outcome never completes.
//!
//! `pmf` sums with `tail` and `fail` to 1. The CDF at time `t` is the mass on grid points `≤ t`. It
//! does not include the tail, and it does not include failure.
//!
//! `uniform` and `exp` are placed so the discrete CDF equals the continuous CDF at every grid point
//! and lies below it between points (the discrete CDF is constant between grid points). That match
//! is exact only for a single constructor. [`DeltaQ::seq`] convolves the discrete distributions, which
//! is the exact ΔQSD operator on the grid and an approximation of the continuous convolution: each
//! composition can shift probability by up to one bin. A smaller `dt` shrinks the gap; the cost is a
//! longer grid (capped at [`MAX_BINS`] points).
//!
//! Mass past the horizon stays in `tail`. It still counts as success, and as a miss for every deadline
//! on the grid. It is not turned into failure. Choose a horizon that covers the deadlines you ask about.
//!
//! Failure mass does not depend on the grid. Sequential composition, races, all-to-finish and mixtures
//! combine it exactly, whatever `dt` is.

pub mod check;
pub mod parse;

/// Most grid points a ΔQ may have. Past this, raise `dt` or lower `horizon`.
pub const MAX_BINS: usize = 8192;

/// Comparison tolerance for the partial order and for requirement checks.
pub const ORDER_EPS: f64 = 1e-8;

/// Uniform grid `0, dt, …, (bins − 1)·dt`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
    pub dt: f64,
    pub bins: usize,
}

impl Grid {
    /// Grid covering `0..=horizon` with spacing `dt`. The last point is the greatest multiple of `dt`
    /// that is `≤ horizon`.
    pub fn new(dt: f64, horizon: f64) -> Result<Grid, String> {
        if !(dt.is_finite() && dt > 0.0) {
            return Err("dt must be a positive finite number".into());
        }
        if !(horizon.is_finite() && horizon >= 0.0) {
            return Err("horizon must be a finite number that is >= 0".into());
        }
        let bins = (horizon / dt).floor() as usize + 1;
        if bins > MAX_BINS {
            return Err(format!("the time grid has {bins} points and the maximum is {MAX_BINS}; raise dt or lower horizon"));
        }
        Ok(Grid { dt, bins })
    }

    pub fn time(&self, i: usize) -> f64 {
        i as f64 * self.dt
    }

    /// Last represented time, `(bins − 1)·dt`.
    pub fn last(&self) -> f64 {
        (self.bins - 1) as f64 * self.dt
    }

    /// Greatest index `i` with `i·dt ≤ t`, if `t` is at least 0.
    pub fn index_at_most(&self, t: f64) -> Option<usize> {
        if !(t >= 0.0) {
            return None;
        }
        let i = (t / self.dt + 1e-9).floor() as usize;
        Some(i.min(self.bins - 1))
    }
}

/// One draw from a ΔQ. `Bin(i)` is completion at time `i·dt`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Draw {
    Bin(usize),
    /// Completed, but after the last grid point.
    Late,
    /// Never completes.
    Never,
}

/// An improper delay distribution on a [`Grid`].
#[derive(Clone, Debug)]
pub struct DeltaQ {
    pmf: Vec<f64>,
    tail: f64,
    fail: f64,
    dt: f64,
    /// `cdf[k] = Σ pmf[0..=k]`.
    cdf: Vec<f64>,
}

impl DeltaQ {
    fn pack(dt: f64, pmf: Vec<f64>, mut tail: f64, mut fail: f64) -> DeltaQ {
        let mut pmf = pmf;
        for p in &mut pmf {
            if *p < 0.0 && *p > -1e-12 {
                *p = 0.0;
            }
        }
        if tail < 0.0 && tail > -1e-12 {
            tail = 0.0;
        }
        if fail < 0.0 && fail > -1e-12 {
            fail = 0.0;
        }
        let mut cdf = Vec::with_capacity(pmf.len());
        let mut acc = 0.0;
        for p in &pmf {
            acc += *p;
            cdf.push(acc);
        }
        DeltaQ {
            pmf,
            tail,
            fail,
            dt,
            cdf,
        }
    }

    fn check_grid(grid: &Grid) -> Result<(), String> {
        if grid.bins == 0 || !(grid.dt.is_finite() && grid.dt > 0.0) {
            return Err("the time grid is empty".into());
        }
        Ok(())
    }

    fn same(&self, other: &DeltaQ) -> Result<(), String> {
        if self.pmf.len() != other.pmf.len() || (self.dt - other.dt).abs() > 1e-12 {
            return Err("ΔQ values are on different time grids".into());
        }
        Ok(())
    }

    /// Build from atoms. `pmf[i]` is the probability of delay `i·dt`. The three atoms must be finite
    /// and non-negative; they are not renormalized.
    pub fn from_atoms(grid: &Grid, pmf: Vec<f64>, tail: f64, fail: f64) -> Result<DeltaQ, String> {
        Self::check_grid(grid)?;
        if pmf.len() != grid.bins {
            return Err("the histogram length does not match the grid".into());
        }
        if pmf.iter().any(|p| !p.is_finite() || *p < -1e-12)
            || !tail.is_finite()
            || tail < -1e-12
            || !fail.is_finite()
            || fail < -1e-12
        {
            return Err("a ΔQ atom is negative or not finite".into());
        }
        Ok(Self::pack(grid.dt, pmf, tail, fail))
    }

    /// Probability `s` of completing with conditional CDF `cdf` (`cdf(∞) = 1`), and failure `1 − s`.
    /// The discrete CDF matches `s·cdf` at every grid point.
    fn from_conditional_cdf(
        grid: &Grid,
        success: f64,
        mut cdf_at: impl FnMut(f64) -> f64,
    ) -> Result<DeltaQ, String> {
        Self::check_grid(grid)?;
        if !(success.is_finite() && (0.0..=1.0).contains(&success)) {
            return Err("a success probability must be between 0 and 1".into());
        }
        let n = grid.bins;
        let mut pmf = vec![0.0; n];
        let mut prev = 0.0;
        for i in 0..n {
            let c = cdf_at(grid.time(i)).clamp(0.0, 1.0);
            let step = (c - prev).max(0.0);
            pmf[i] = success * step;
            prev = c.max(prev);
        }
        let tail = success * (1.0 - prev).max(0.0);
        let fail = 1.0 - success;
        Ok(Self::pack(grid.dt, pmf, tail, fail))
    }

    /// Completes at time 0, with probability 1.
    pub fn instant(grid: &Grid) -> DeltaQ {
        Self::det(grid, 0.0).expect("det(0)")
    }

    /// Never completes.
    pub fn never(grid: &Grid) -> DeltaQ {
        Self::pack(grid.dt, vec![0.0; grid.bins], 0.0, 1.0)
    }

    /// Deterministic delay `d` (≥ 0). The mass sits at the first grid point `≥ d`. A delay past the
    /// horizon is tail, not failure.
    pub fn det(grid: &Grid, d: f64) -> Result<DeltaQ, String> {
        if !(d.is_finite() && d >= 0.0) {
            return Err("a deterministic delay must be a finite number >= 0".into());
        }
        Self::from_conditional_cdf(grid, 1.0, |t| if t + 1e-12 >= d { 1.0 } else { 0.0 })
    }

    /// Uniform on `[a, b]`, `0 ≤ a < b`.
    pub fn uniform(grid: &Grid, a: f64, b: f64) -> Result<DeltaQ, String> {
        if !(a.is_finite() && b.is_finite() && a >= 0.0 && b > a) {
            return Err("uniform(a, b) needs a finite range with 0 <= a < b".into());
        }
        Self::from_conditional_cdf(grid, 1.0, |t| {
            if t < a {
                0.0
            } else if t >= b {
                1.0
            } else {
                (t - a) / (b - a)
            }
        })
    }

    /// Exponential delay with rate `λ > 0` (mean `1/λ`). The CDF is `1 − e^{−λt}`.
    pub fn exp(grid: &Grid, rate: f64) -> Result<DeltaQ, String> {
        if !(rate.is_finite() && rate > 0.0) {
            return Err("exp(rate) needs a finite rate > 0".into());
        }
        Self::from_conditional_cdf(grid, 1.0, |t| {
            if t <= 0.0 {
                0.0
            } else {
                1.0 - (-rate * t).exp()
            }
        })
    }

    /// Empirical samples, each equally likely. A sample is placed like [`DeltaQ::det`].
    pub fn empirical(grid: &Grid, samples: &[f64]) -> Result<DeltaQ, String> {
        if samples.is_empty() {
            return Err("emp needs at least one sample".into());
        }
        let mut parts = Vec::with_capacity(samples.len());
        for &t in samples {
            parts.push((1.0, Self::det(grid, t)?));
        }
        Self::mix(&parts)
    }

    /// With probability `p` this never completes; otherwise it is `self`.
    /// `lose(p, q)` is the mixture `p·fail + (1−p)·q`.
    pub fn lose(&self, p: f64) -> Result<DeltaQ, String> {
        if !(p.is_finite() && (0.0..=1.0).contains(&p)) {
            return Err("a failure probability must be between 0 and 1".into());
        }
        let keep = 1.0 - p;
        let pmf = self.pmf.iter().map(|x| x * keep).collect();
        let tail = self.tail * keep;
        let fail = 1.0 - self.success() * keep;
        Ok(Self::pack(self.dt, pmf, tail, fail))
    }

    pub fn grid(&self) -> Grid {
        Grid {
            dt: self.dt,
            bins: self.pmf.len(),
        }
    }
    pub fn pmf(&self) -> &[f64] {
        &self.pmf
    }
    pub fn tail(&self) -> f64 {
        self.tail
    }
    pub fn fail(&self) -> f64 {
        self.fail
    }
    pub fn dt(&self) -> f64 {
        self.dt
    }
    /// Probability of completing at a represented grid point.
    pub fn on_grid(&self) -> f64 {
        self.cdf.last().copied().unwrap_or(0.0)
    }
    /// Probability of eventually completing, including the tail.
    pub fn success(&self) -> f64 {
        self.on_grid() + self.tail
    }
    /// `P(delay ≤ t)` on this discrete ΔQ. The tail is not included.
    pub fn cdf(&self, t: f64) -> f64 {
        match self.grid().index_at_most(t) {
            Some(i) => self.cdf_index(i),
            None => 0.0,
        }
    }
    pub fn cdf_index(&self, i: usize) -> f64 {
        self.cdf[i.min(self.cdf.len() - 1)]
    }
    /// Smallest grid time whose CDF is at least `p`. `None` when the success mass never reaches `p`
    /// (the rest is tail or failure).
    pub fn quantile(&self, p: f64) -> Option<f64> {
        if !(p.is_finite() && p >= 0.0) {
            return None;
        }
        if p <= 0.0 {
            return Some(0.0);
        }
        for (i, c) in self.cdf.iter().enumerate() {
            if *c + 1e-12 >= p {
                return Some(self.grid().time(i));
            }
        }
        None
    }

    /// `P(not completed by t)`, which is `1 − CDF(t)`. That covers late success, failure and any mass
    /// the analysis has not resolved.
    pub fn timeout(&self, t: f64) -> f64 {
        1.0 - self.cdf(t)
    }

    /// Sequential composition: convolution of the delays. The result completes only when both do, and
    /// the delay is the sum. A sum past the horizon, or a success in the tail of either operand, is tail.
    pub fn seq(&self, other: &DeltaQ) -> Result<DeltaQ, String> {
        self.same(other)?;
        let n = self.pmf.len();
        let mut pmf = vec![0.0; n];
        for i in 0..n {
            let a = self.pmf[i];
            if a == 0.0 {
                continue;
            }
            for j in 0..n - i {
                pmf[i + j] += a * other.pmf[j];
            }
        }
        let success = self.success() * other.success();
        let on = pmf.iter().sum::<f64>();
        let tail = (success - on).max(0.0);
        let fail = 1.0 - success;
        Ok(Self::pack(self.dt, pmf, tail, fail))
    }

    /// Sequential composition of one or more ΔQs, left to right.
    pub fn seq_all(parts: &[DeltaQ]) -> Result<DeltaQ, String> {
        if parts.is_empty() {
            return Err("seq needs at least one ΔQ".into());
        }
        let mut acc = parts[0].clone();
        for p in &parts[1..] {
            acc = acc.seq(p)?;
        }
        Ok(acc)
    }

    /// First-to-finish of independent alternatives: `CDF = 1 − ∏(1 − CDFᵢ)`.
    /// The failure mass is `∏ failᵢ`.
    pub fn first(parts: &[DeltaQ]) -> Result<DeltaQ, String> {
        combine(parts, Combine::First)
    }

    /// All-to-finish of independent branches: `CDF = ∏ CDFᵢ`.
    /// The success mass is `∏ successᵢ`.
    pub fn all(parts: &[DeltaQ]) -> Result<DeltaQ, String> {
        combine(parts, Combine::All)
    }

    /// Probabilistic choice. Weights must be finite and non-negative, and at least one must be
    /// positive. They are normalized to sum to 1.
    pub fn mix(parts: &[(f64, DeltaQ)]) -> Result<DeltaQ, String> {
        if parts.is_empty() {
            return Err("mix needs at least one alternative".into());
        }
        let mut sum = 0.0;
        for (w, q) in parts {
            if !w.is_finite() || *w < 0.0 {
                return Err("a mixture weight must be a finite number >= 0".into());
            }
            parts[0].1.same(q)?;
            sum += *w;
        }
        if sum <= 0.0 {
            return Err("a mixture needs a positive total weight".into());
        }
        let n = parts[0].1.pmf.len();
        let mut pmf = vec![0.0; n];
        let mut tail = 0.0;
        let mut fail = 0.0;
        for (w, q) in parts {
            let p = w / sum;
            if p == 0.0 {
                continue;
            }
            for i in 0..n {
                pmf[i] += p * q.pmf[i];
            }
            tail += p * q.tail;
            fail += p * q.fail;
        }
        Ok(Self::pack(parts[0].1.dt, pmf, tail, fail))
    }

    /// `self` is better than `other` when its CDF is everywhere at least as high, including the
    /// completed mass at infinity. Equal distributions compare as better.
    pub fn better_than(&self, other: &DeltaQ, eps: f64) -> bool {
        if self.same(other).is_err() {
            return false;
        }
        for i in 0..self.cdf.len() {
            if self.cdf[i] + eps < other.cdf[i] {
                return false;
            }
        }
        self.success() + eps >= other.success()
    }

    /// The weakest ΔQ that a system must dominate in order to meet the milestones and the failure bound.
    ///
    /// A milestone `(p, t)` requires `CDF(t) ≥ p`. `fail_at_most` requires the success mass to be at
    /// least `1 − ε`. Where the failure bound is stricter than the milestones, the extra success sits
    /// in the tail: it must happen eventually, but no deadline on the grid asks for it.
    pub fn requirement(
        grid: &Grid,
        milestones: &[(f64, f64)],
        fail_at_most: Option<f64>,
    ) -> Result<DeltaQ, String> {
        Self::check_grid(grid)?;
        let n = grid.bins;
        let mut bound = vec![0.0; n];
        for &(p, t) in milestones {
            if !(p.is_finite() && p > 0.0 && p <= 1.0 + 1e-12) {
                return Err("a requirement probability must be in (0, 1]".into());
            }
            if !(t.is_finite() && t >= 0.0) {
                return Err("a requirement deadline must be a finite number >= 0".into());
            }
            let p = p.min(1.0);
            let i = grid.index_at_most(t).unwrap_or(0);
            for b in bound.iter_mut().skip(i) {
                if *b < p {
                    *b = p;
                }
            }
        }
        let on_grid = bound.last().copied().unwrap_or(0.0);
        let success = match fail_at_most {
            Some(f) => {
                if !(f.is_finite() && (0.0..=1.0).contains(&f)) {
                    return Err("FAIL <= p needs a probability between 0 and 1".into());
                }
                (1.0 - f).max(on_grid)
            }
            None => on_grid,
        };
        if success > 1.0 + 1e-9 {
            return Err("the requirement asks for more probability than 1".into());
        }
        let success = success.min(1.0);
        let mut pmf = vec![0.0; n];
        let mut prev = 0.0;
        for i in 0..n {
            let c = bound[i].min(success);
            pmf[i] = (c - prev).max(0.0);
            prev = c;
        }
        let tail = (success - prev).max(0.0);
        let fail = (1.0 - success).max(0.0);
        Ok(Self::pack(grid.dt, pmf, tail, fail))
    }

    /// Inverse-transform sample. `u` is in `[0, 1)`.
    pub fn draw(&self, u: f64) -> Draw {
        let u = if u.is_finite() {
            u.clamp(0.0, 0.9999999999999999)
        } else {
            0.0
        };
        let mut acc = 0.0;
        for (i, p) in self.pmf.iter().enumerate() {
            acc += *p;
            if u < acc {
                return Draw::Bin(i);
            }
        }
        acc += self.tail;
        if u < acc {
            Draw::Late
        } else {
            Draw::Never
        }
    }

    /// Total variation from 1 of the three atoms. Zero for a well-formed ΔQ, up to rounding.
    pub fn mass_gap(&self) -> f64 {
        self.on_grid() + self.tail + self.fail - 1.0
    }
}

enum Combine {
    First,
    All,
}

fn combine(parts: &[DeltaQ], how: Combine) -> Result<DeltaQ, String> {
    if parts.is_empty() {
        return Err("a combination needs at least one ΔQ".into());
    }
    let n = parts[0].pmf.len();
    for p in parts {
        parts[0].same(p)?;
    }
    let mut cdf = vec![0.0; n];
    match how {
        Combine::First => {
            for k in 0..n {
                let mut miss = 1.0;
                for p in parts {
                    miss *= 1.0 - p.cdf[k];
                }
                cdf[k] = 1.0 - miss;
            }
        }
        Combine::All => {
            for k in 0..n {
                let mut hit = 1.0;
                for p in parts {
                    hit *= p.cdf[k];
                }
                cdf[k] = hit;
            }
        }
    }
    let mut pmf = vec![0.0; n];
    pmf[0] = cdf[0].max(0.0);
    for k in 1..n {
        pmf[k] = (cdf[k] - cdf[k - 1]).max(0.0);
    }
    let success = match how {
        Combine::First => {
            let mut fail = 1.0;
            for p in parts {
                fail *= p.fail;
            }
            1.0 - fail
        }
        Combine::All => {
            let mut s = 1.0;
            for p in parts {
                s *= p.success();
            }
            s
        }
    };
    let on = pmf.iter().sum::<f64>();
    let tail = (success - on).max(0.0);
    let fail = 1.0 - success;
    Ok(DeltaQ::pack(parts[0].dt, pmf, tail, fail))
}

/// Seeded generator used to sample ΔQs. The same seed repeats the same draws.
#[derive(Clone, Debug)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        let mut r = Rng(seed);
        // mix the zero seed away from the fixed point of the step
        r.next();
        r
    }
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    /// A number in `[0, 1)`.
    pub fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / ((1u64 << 53) as f64)
    }
    /// An integer in `0..n` (`n > 0`).
    pub fn below(&mut self, n: usize) -> usize {
        ((self.next() as u128 * n as u128) >> 64) as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn g() -> Grid {
        Grid::new(1.0, 20.0).unwrap()
    }
    fn close(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-9, "{a} != {b}");
    }
    fn mass(q: &DeltaQ) {
        assert!(q.mass_gap().abs() < 1e-8, "mass gap {}", q.mass_gap());
        assert!(q.pmf().iter().all(|p| *p >= -1e-15));
        assert!(q.tail() >= -1e-15 && q.fail() >= -1e-12);
    }

    #[test]
    fn deterministic_and_convolution() {
        let g = g();
        let a = DeltaQ::det(&g, 2.0).unwrap();
        let b = DeltaQ::det(&g, 3.0).unwrap();
        mass(&a);
        close(a.cdf(1.0), 0.0);
        close(a.cdf(2.0), 1.0);
        close(a.pmf()[2], 1.0);
        let s = a.seq(&b).unwrap();
        mass(&s);
        close(s.pmf()[5], 1.0);
        close(s.cdf(4.0), 0.0);
        close(s.cdf(5.0), 1.0);
        let three = DeltaQ::seq_all(&[
            DeltaQ::det(&g, 1.0).unwrap(),
            DeltaQ::det(&g, 2.0).unwrap(),
            DeltaQ::det(&g, 3.0).unwrap(),
        ])
        .unwrap();
        close(three.pmf()[6], 1.0);
        // past the horizon: success, not failure
        let late = DeltaQ::det(&Grid::new(1.0, 4.0).unwrap(), 10.0).unwrap();
        close(late.tail(), 1.0);
        close(late.fail(), 0.0);
        let later = late
            .seq(&DeltaQ::det(&Grid::new(1.0, 4.0).unwrap(), 1.0).unwrap())
            .unwrap();
        close(later.tail(), 1.0);
        close(later.fail(), 0.0);
    }

    #[test]
    fn failure_mass_compounds_exactly() {
        let g = g();
        let a = DeltaQ::det(&g, 1.0).unwrap().lose(0.5).unwrap();
        let b = DeltaQ::det(&g, 2.0).unwrap().lose(0.25).unwrap();
        mass(&a);
        close(a.fail(), 0.5);
        close(a.pmf()[1], 0.5);
        let s = a.seq(&b).unwrap();
        mass(&s);
        // success 0.5 * 0.75 = 0.375 at delay 3
        close(s.pmf()[3], 0.375);
        close(s.fail(), 1.0 - 0.375);
        close(s.success(), 0.375);
        // the failure arithmetic does not depend on the grid
        let g2 = Grid::new(0.5, 30.0).unwrap();
        let s2 = DeltaQ::exp(&g2, 1.0)
            .unwrap()
            .lose(0.3)
            .unwrap()
            .seq(&DeltaQ::exp(&g2, 2.0).unwrap().lose(0.4).unwrap())
            .unwrap();
        mass(&s2);
        close(s2.fail(), 1.0 - 0.7 * 0.6);
    }

    #[test]
    fn first_all_and_mixture() {
        let g = g();
        // improper point masses, checked by hand
        let a = DeltaQ::det(&g, 1.0).unwrap().lose(0.2).unwrap(); // 0.8 at t=1
        let b = DeltaQ::det(&g, 3.0).unwrap().lose(0.5).unwrap(); // 0.5 at t=3
        let race = DeltaQ::first(&[a.clone(), b.clone()]).unwrap();
        mass(&race);
        close(race.cdf(0.0), 0.0);
        close(race.cdf(1.0), 0.8);
        close(race.cdf(2.0), 0.8);
        close(race.cdf(3.0), 0.9);
        close(race.fail(), 0.1); // both fail
        close(race.pmf()[1], 0.8);
        close(race.pmf()[3], 0.1);
        assert!(race.better_than(&a, 1e-9)); // a race is at least as good as either runner
        let both = DeltaQ::all(&[a.clone(), b.clone()]).unwrap();
        mass(&both);
        close(both.cdf(2.0), 0.0);
        close(both.cdf(3.0), 0.4);
        close(both.fail(), 0.6);
        close(both.success(), 0.4);
        assert!(a.better_than(&both, 1e-9));
        let m = DeltaQ::mix(&[(0.25, a), (0.75, b)]).unwrap();
        mass(&m);
        close(m.pmf()[1], 0.25 * 0.8);
        close(m.pmf()[3], 0.75 * 0.5);
        close(m.fail(), 0.25 * 0.2 + 0.75 * 0.5);
        // weights are normalized
        let m2 = DeltaQ::mix(&[
            (1.0, DeltaQ::det(&g, 1.0).unwrap()),
            (1.0, DeltaQ::det(&g, 4.0).unwrap()),
        ])
        .unwrap();
        close(m2.pmf()[1], 0.5);
        close(m2.pmf()[4], 0.5);
        // pure shapes
        let race_det = DeltaQ::first(&[
            DeltaQ::det(&g, 5.0).unwrap(),
            DeltaQ::det(&g, 1.0).unwrap(),
            DeltaQ::det(&g, 3.0).unwrap(),
        ])
        .unwrap();
        close(race_det.pmf()[1], 1.0);
        let all_det = DeltaQ::all(&[
            DeltaQ::det(&g, 5.0).unwrap(),
            DeltaQ::det(&g, 1.0).unwrap(),
            DeltaQ::det(&g, 3.0).unwrap(),
        ])
        .unwrap();
        close(all_det.pmf()[5], 1.0);
    }

    #[test]
    fn continuous_constructors_match_the_cdf_on_the_grid() {
        let g = Grid::new(1.0, 40.0).unwrap();
        let u = DeltaQ::uniform(&g, 0.0, 10.0).unwrap();
        mass(&u);
        for k in 0..=10 {
            close(u.cdf(k as f64), (k as f64 / 10.0).min(1.0));
        }
        // between grid points the discrete CDF stays at the previous point (a lower bound)
        close(u.cdf(4.5), 0.4);
        let rate = 0.05;
        let e = DeltaQ::exp(&g, rate).unwrap();
        mass(&e);
        for k in 0..=40 {
            let t = k as f64;
            close(e.cdf(t), 1.0 - (-rate * t).exp());
        }
        // a race of independent exponentials is exponential with the summed rate, at grid points
        let r2 = 0.02;
        let race = DeltaQ::first(&[e, DeltaQ::exp(&g, r2).unwrap()]).unwrap();
        mass(&race);
        for k in [0, 1, 7, 40] {
            let t = k as f64;
            close(race.cdf(t), 1.0 - (-(rate + r2) * t).exp());
        }
        let samples = DeltaQ::empirical(&g, &[2.0, 2.0, 5.0, 5.0]).unwrap();
        close(samples.pmf()[2], 0.5);
        close(samples.pmf()[5], 0.5);
        close(samples.fail(), 0.0);
    }

    #[test]
    fn partial_order_and_requirements() {
        let g = g();
        let fast = DeltaQ::det(&g, 1.0).unwrap();
        let slow = DeltaQ::det(&g, 2.0).unwrap();
        assert!(fast.better_than(&slow, 1e-12));
        assert!(fast.better_than(&fast, 1e-12));
        assert!(!slow.better_than(&fast, 1e-12));
        let lossy = fast.lose(0.1).unwrap();
        assert!(fast.better_than(&lossy, 1e-12));
        assert!(!lossy.better_than(&fast, 1e-12));
        let req = DeltaQ::requirement(&g, &[(0.95, 5.0)], Some(0.01)).unwrap();
        assert!(DeltaQ::det(&g, 5.0).unwrap().better_than(&req, ORDER_EPS));
        assert!(!DeltaQ::det(&g, 6.0).unwrap().better_than(&req, ORDER_EPS));
        assert!(!DeltaQ::det(&g, 5.0)
            .unwrap()
            .lose(0.05)
            .unwrap()
            .better_than(&req, ORDER_EPS));
        // "eventually 99%" with no deadline: only the success mass is constrained
        let eventually = DeltaQ::requirement(&g, &[], Some(0.01)).unwrap();
        close(eventually.cdf(g.last()), 0.0);
        close(eventually.success(), 0.99);
        close(eventually.tail(), 0.99);
        assert!(DeltaQ::det(&g, 1000.0)
            .unwrap()
            .better_than(&eventually, ORDER_EPS));
        // two milestones, and a failure bound tighter than the last milestone: the gap is tail
        let stepped = DeltaQ::requirement(&g, &[(0.5, 2.0), (0.95, 10.0)], Some(0.01)).unwrap();
        close(stepped.cdf(1.0), 0.0);
        close(stepped.cdf(2.0), 0.5);
        close(stepped.cdf(9.0), 0.5);
        close(stepped.cdf(10.0), 0.95);
        close(stepped.success(), 0.99);
        close(stepped.tail(), 0.04);
        close(stepped.fail(), 0.01);
    }

    #[test]
    fn sampling_matches_a_deterministic_composition() {
        let g = g();
        let q = DeltaQ::det(&g, 2.0)
            .unwrap()
            .seq(&DeltaQ::det(&g, 3.0).unwrap())
            .unwrap();
        let mut rng = Rng::new(1);
        for _ in 0..1000 {
            assert_eq!(q.draw(rng.unit()), Draw::Bin(5));
        }
        let race =
            DeltaQ::first(&[DeltaQ::det(&g, 2.0).unwrap(), DeltaQ::det(&g, 5.0).unwrap()]).unwrap();
        for _ in 0..200 {
            assert_eq!(race.draw(rng.unit()), Draw::Bin(2));
        }
        let dead = DeltaQ::never(&g);
        for _ in 0..50 {
            assert_eq!(dead.draw(rng.unit()), Draw::Never);
        }
        let late = DeltaQ::det(&Grid::new(1.0, 3.0).unwrap(), 10.0).unwrap();
        assert_eq!(late.draw(0.0), Draw::Late);
    }

    #[test]
    fn mixture_samples_track_the_weights() {
        let g = g();
        let q = DeltaQ::mix(&[
            (0.5, DeltaQ::det(&g, 1.0).unwrap()),
            (0.5, DeltaQ::det(&g, 2.0).unwrap()),
        ])
        .unwrap();
        let mut rng = Rng::new(7);
        let mut ones = 0;
        let n = 10_000;
        for _ in 0..n {
            match q.draw(rng.unit()) {
                Draw::Bin(1) => ones += 1,
                Draw::Bin(2) => {}
                other => panic!("unexpected {other:?}"),
            }
        }
        assert!(
            (ones as i64 - (n / 2) as i64).unsigned_abs() < 500,
            "{ones}"
        );
    }
}
