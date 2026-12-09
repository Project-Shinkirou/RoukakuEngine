use std::time::{Duration, Instant};

/// A nonblocking schedule for new renders. Simulation and audio can tick
/// independently while rendering waits for the next eligible instant.
#[derive(Debug, Default)]
pub struct FramePacer {
    last_render: Option<Instant>,
    next_refresh: Option<Instant>,
    refresh_period: Duration,
    minimum_interval: Duration,
}

impl FramePacer {
    /// Replace the latest display estimate. A missing estimate uses only the
    /// explicit render interval, if any.
    pub fn update(
        &mut self,
        next_refresh: Option<Instant>,
        refresh_period: Duration,
        minimum_interval: Duration,
    ) {
        self.next_refresh = next_refresh;
        self.refresh_period = refresh_period;
        self.minimum_interval = minimum_interval;
    }

    /// The delay before rendering may start. Expired refresh hints do not
    /// block rendering if the host has stopped issuing them.
    pub fn delay(&self, now: Instant) -> Duration {
        let limit_delay = self.last_render.map_or(Duration::ZERO, |last| {
            self.minimum_interval
                .saturating_sub(now.saturating_duration_since(last))
        });
        let refresh_delay =
            self.last_render
                .zip(self.next_refresh)
                .map_or(Duration::ZERO, |(last, next)| {
                    // Render once in the interval leading up to this refresh.
                    // If it has already consumed a render, wait for the boundary.
                    if !self.refresh_period.is_zero()
                        && last >= next.checked_sub(self.refresh_period).unwrap_or(next)
                    {
                        next.saturating_duration_since(now)
                    } else {
                        Duration::ZERO
                    }
                });
        limit_delay.max(refresh_delay)
    }

    pub fn rendered(&mut self, now: Instant) {
        self.last_render = Some(now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refresh_interval_accepts_one_render_and_an_expired_hint_never_blocks() {
        let start = Instant::now();
        let period = Duration::from_millis(8);
        let mut pace = FramePacer::default();
        pace.update(Some(start + period), period, Duration::ZERO);
        assert!(pace.delay(start).is_zero());
        pace.rendered(start);
        assert_eq!(pace.delay(start), period);
        assert!(pace.delay(start + period).is_zero());
    }

    #[test]
    fn a_limit_works_without_display_timing() {
        let start = Instant::now();
        let period = Duration::from_millis(17);
        let mut pace = FramePacer::default();
        pace.update(None, Duration::ZERO, period);
        pace.rendered(start);
        assert_eq!(
            pace.delay(start + Duration::from_millis(5)),
            Duration::from_millis(12)
        );
        assert!(pace.delay(start + period).is_zero());
    }
}
