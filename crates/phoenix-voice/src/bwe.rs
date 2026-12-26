use std::time::{Duration, Instant};

const STEP_DOWN_COOLDOWN: Duration = Duration::from_millis(1500);
const STEP_UP_COOLDOWN: Duration = Duration::from_secs(2);
const NACK_WINDOW: Duration = Duration::from_secs(2);
const NACK_BURST_THRESHOLD: u32 = 15;
const CLEAN_REPORTS_FOR_RAMP: u32 = 2;
const HEAVY_LOSS_THRESHOLD: f32 = 0.10;
const MODERATE_LOSS_THRESHOLD: f32 = 0.03;
const CLEAN_LOSS_THRESHOLD: f32 = 0.02;

#[derive(Debug, Clone)]
pub struct BitrateController {
    min_bps: u32,
    max_bps: u32,
    current_bps: u32,
    last_change: Option<Instant>,
    nack_window_start: Instant,
    nacks_in_window: u32,
    clean_reports: u32,
}

impl BitrateController {
    pub fn new(min_bps: u32, max_bps: u32, initial_bps: u32) -> Self {
        let max_bps = max_bps.max(1);
        let min_bps = min_bps.min(max_bps);
        Self {
            min_bps,
            max_bps,
            current_bps: initial_bps.clamp(min_bps, max_bps),
            last_change: None,
            nack_window_start: Instant::now(),
            nacks_in_window: 0,
            clean_reports: 0,
        }
    }

    pub fn set_bounds(&mut self, min_bps: u32, max_bps: u32) -> u32 {
        self.max_bps = max_bps.max(1);
        self.min_bps = min_bps.min(self.max_bps);
        self.current_bps = self.current_bps.clamp(self.min_bps, self.max_bps);
        self.current_bps
    }

    pub fn current(&self) -> u32 {
        self.current_bps
    }

    fn cooled_down(&self, now: Instant, min_wait: Duration) -> bool {
        self.last_change.is_none_or(|t| now.saturating_duration_since(t) >= min_wait)
    }

    fn apply(&mut self, next: u32, now: Instant) -> Option<u32> {
        let clamped = next.clamp(self.min_bps, self.max_bps);
        if clamped == self.current_bps {
            return None;
        }
        self.current_bps = clamped;
        self.last_change = Some(now);
        Some(clamped)
    }

    pub fn on_receiver_report(&mut self, fraction_lost: u8, now: Instant) -> Option<u32> {
        let loss = fraction_lost as f32 / 256.0;
        if loss >= HEAVY_LOSS_THRESHOLD {
            self.clean_reports = 0;
            if !self.cooled_down(now, STEP_DOWN_COOLDOWN) {
                return None;
            }
            let next = (u64::from(self.current_bps) * 3 / 4) as u32;
            return self.apply(next, now);
        }
        if loss >= MODERATE_LOSS_THRESHOLD {
            self.clean_reports = 0;
            if !self.cooled_down(now, STEP_DOWN_COOLDOWN) {
                return None;
            }
            let next = (u64::from(self.current_bps) * 9 / 10) as u32;
            return self.apply(next, now);
        }
        if loss < CLEAN_LOSS_THRESHOLD {
            self.clean_reports = self.clean_reports.saturating_add(1);
            if self.clean_reports >= CLEAN_REPORTS_FOR_RAMP && self.cooled_down(now, STEP_UP_COOLDOWN) {
                let pct_up = (u64::from(self.current_bps) * 108 / 100) as u32;
                let step_up = self.current_bps.saturating_add(50_000);
                return self.apply(pct_up.max(step_up), now);
            }
        } else {
            self.clean_reports = 0;
        }
        None
    }

    pub fn on_nack_burst(&mut self, lost_count: usize, now: Instant) -> Option<u32> {
        if now.saturating_duration_since(self.nack_window_start) >= NACK_WINDOW {
            self.nack_window_start = now;
            self.nacks_in_window = 0;
        }
        self.nacks_in_window = self.nacks_in_window.saturating_add(lost_count.min(u32::MAX as usize) as u32);
        if self.nacks_in_window < NACK_BURST_THRESHOLD {
            return None;
        }
        self.clean_reports = 0;
        if !self.cooled_down(now, STEP_DOWN_COOLDOWN) {
            return None;
        }
        self.nacks_in_window = 0;
        let next = (u64::from(self.current_bps) * 85 / 100) as u32;
        self.apply(next, now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heavy_and_moderate_loss_step_down_and_clamp_at_min() {
        let t0 = Instant::now();
        let mut c = BitrateController::new(200_000, 2_000_000, 2_000_000);
        // 30 / 256 = ~11.7% loss -> * 3/4
        assert_eq!(c.on_receiver_report(30, t0), Some(1_500_000));
        // Cooldown suppresses immediate second drop
        assert_eq!(c.on_receiver_report(60, t0 + Duration::from_millis(500)), None);
        // 12 / 256 = ~4.7% loss -> * 9/10
        assert_eq!(c.on_receiver_report(12, t0 + Duration::from_secs(2)), Some(1_350_000));
        let mut t = t0 + Duration::from_secs(4);
        for _ in 0..20 {
            c.on_receiver_report(128, t);
            t += Duration::from_secs(2);
        }
        assert_eq!(c.current(), 200_000);
        assert_eq!(c.on_receiver_report(128, t), None);
    }

    #[test]
    fn clean_reports_ramp_up_to_max() {
        let t0 = Instant::now();
        let mut c = BitrateController::new(200_000, 1_000_000, 600_000);
        // Single clean report does not ramp yet
        assert_eq!(c.on_receiver_report(0, t0), None);
        // Second clean report ramps up (max(600k*1.08=648k, 650k) = 650k)
        assert_eq!(c.on_receiver_report(0, t0 + Duration::from_millis(100)), Some(650_000));
        // Immediate clean report blocked by cooldown
        assert_eq!(c.on_receiver_report(0, t0 + Duration::from_millis(500)), None);
        let mut t = t0 + Duration::from_secs(3);
        for _ in 0..20 {
            c.on_receiver_report(0, t);
            t += Duration::from_secs(3);
        }
        assert_eq!(c.current(), 1_000_000);
    }

    #[test]
    fn nack_burst_triggers_step_down() {
        let t0 = Instant::now();
        let mut c = BitrateController::new(200_000, 2_000_000, 1_000_000);
        assert_eq!(c.on_nack_burst(8, t0), None);
        assert_eq!(c.on_nack_burst(7, t0 + Duration::from_millis(500)), Some(850_000));
        // Window reset after 2s ignores stale NACKs
        assert_eq!(c.on_nack_burst(10, t0 + Duration::from_secs(3)), None);
    }
}
