use std::collections::VecDeque;

pub const EXCESS_PCT: f64 = 100.0;
pub const SUSTAIN_S: usize = 30;
pub const BASELINE_WINDOW_S: usize = 30 * 60;
pub const BASELINE_SEED_S: usize = 2 * 60;
pub const BASELINE_PCTL: f64 = 0.20;

#[derive(Debug, Clone, Default)]
pub struct CpuBaseline {
    vals: VecDeque<(f64, f64)>,
    clock: crate::telemetry::ClockGap,
}

impl CpuBaseline {
    pub fn push_awake(&mut self, t: f64, mono: f64, other_cpu_pct: Option<f64>) -> Option<f64> {
        if self.clock.step(t, mono).is_some() {
            self.vals.clear();
        }
        self.push_at(t, other_cpu_pct)
    }

    pub fn push_at(&mut self, t: f64, other_cpu_pct: Option<f64>) -> Option<f64> {
        while self.vals.front().is_some_and(|&(t0, _)| t - t0 >= BASELINE_WINDOW_S as f64) {
            self.vals.pop_front();
        }
        let v = other_cpu_pct.filter(|v| v.is_finite())?;
        self.vals.push_back((t, v));
        while self.vals.len() > BASELINE_WINDOW_S {
            self.vals.pop_front();
        }
        Some(v - self.baseline()?)
    }

    pub fn push(&mut self, other_cpu_pct: Option<f64>) -> Option<f64> {
        let t = self.vals.back().map_or(0.0, |&(t, _)| t + 1.0);
        self.push_at(t, other_cpu_pct)
    }

    pub fn baseline(&self) -> Option<f64> {
        if self.vals.len() < BASELINE_SEED_S {
            return None;
        }
        let mut v: Vec<f64> = self.vals.iter().map(|&(_, v)| v).collect();
        v.sort_by(f64::total_cmp);
        let i = ((v.len() - 1) as f64 * BASELINE_PCTL).round() as usize;
        Some(v[i])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn background(level: f64, i: usize) -> f64 {
        level * (1.0 + 0.05 * (((i * 37) % 11) as f64 / 5.0 - 1.0))
    }

    #[test]
    fn a_sleep_reseeds_the_cpu_baseline() {
        let mut b = CpuBaseline::default();
        for i in 0..600 {
            b.push_awake(1000.0 + i as f64, i as f64, Some(background(150.0, i)));
        }
        assert!(b.baseline().is_some());
        let (wall, mono) = (1000.0 + 600.0 + 600.0, 600.0);
        assert_eq!(b.push_awake(wall, mono, Some(40.0)), None, "seeding again after the wake");
        for i in 1..BASELINE_SEED_S {
            b.push_awake(wall + i as f64, mono + i as f64, Some(40.0));
        }
        assert_eq!(b.baseline(), Some(40.0), "the post-wake load is the new baseline, not the old 150%");
        let mut awake = CpuBaseline::default();
        for i in 0..600 {
            awake.push_awake(1000.0 + i as f64, i as f64, Some(background(150.0, i)));
        }
        assert!(awake.push_awake(1600.0, 600.0, Some(40.0)).is_some());
    }

    #[test]
    fn the_baseline_is_a_rolling_20th_percentile_over_30_minutes() {
        let mut b = CpuBaseline::default();
        for _ in 0..BASELINE_SEED_S - 1 {
            assert_eq!(b.push(Some(100.0)), None, "seeding");
        }
        assert_eq!(b.push(Some(100.0)), Some(0.0), "seeded at {BASELINE_SEED_S} s");
        assert_eq!(b.push(None), None, "a missing reading has no excess");
        for _ in BASELINE_SEED_S..10 * 60 {
            b.push(Some(100.0));
        }
        for _ in 0..20 * 60 {
            b.push(Some(400.0));
        }
        assert_eq!(b.baseline(), Some(100.0), "the quiet third still holds the 20th percentile");
        assert_eq!(b.push(Some(400.0)), Some(300.0));
        for _ in 0..BASELINE_WINDOW_S {
            b.push(Some(400.0));
        }
        assert_eq!(b.baseline(), Some(400.0), "30 minutes later the window has rolled");
    }

    #[test]
    fn an_hour_away_ages_the_baseline_out() {
        let mut b = CpuBaseline::default();
        let t0 = 1_790_000_000.0;
        for i in 0..BASELINE_WINDOW_S {
            b.push_at(t0 + i as f64, Some(100.0));
        }
        assert_eq!(b.baseline(), Some(100.0));
        let back = t0 + BASELINE_WINDOW_S as f64 + 3600.0;
        assert_eq!(b.push_at(back, Some(300.0)), None, "the old readings are gone: seeding again");
        for i in 1..BASELINE_SEED_S - 1 {
            assert_eq!(b.push_at(back + i as f64, Some(300.0)), None, "still seeding at {i} s");
        }
        assert_eq!(b.push_at(back + (BASELINE_SEED_S - 1) as f64, Some(300.0)), Some(0.0), "seeded from now, not from an hour ago");
        let mut c = CpuBaseline::default();
        for i in 0..BASELINE_SEED_S {
            c.push_at(t0 + i as f64, Some(100.0));
        }
        assert_eq!(c.push_at(t0 + 600.0, Some(150.0)), Some(50.0), "10 minutes paused: the baseline holds");
        assert_eq!(c.push_at(t0 + 7200.0, None), None);
        assert_eq!(c.baseline(), None, "two hours on, a missing reading has still aged it out");
    }
}
