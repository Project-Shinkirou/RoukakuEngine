//! Integer media time arithmetic. Callers decide which clock drives the VM.
use std::collections::VecDeque;
use std::num::NonZeroU32;

pub fn align_pts(
    next: &mut Option<u64>,
    pts_us: u64,
    frames: u32,
    rate: u32,
    tolerance: u64,
) -> Option<u64> {
    let hz = u128::from(NonZeroU32::new(rate)?.get());
    let rounded = u64::try_from((u128::from(pts_us) * hz + 500_000) / 1_000_000).ok()?;
    let first = next
        .filter(|n| n.abs_diff(rounded) <= tolerance)
        .unwrap_or(rounded);
    let aligned = u64::try_from(u128::from(first) * 1_000_000 / hz).ok()?;
    *next = first.checked_add(u64::from(frames));
    Some(aligned)
}

/// Maps device frame positions to actual media time, excluding device silence.
#[derive(Default)]
pub struct PlayedSpans(VecDeque<Span>);
struct Span {
    start: u64,
    len: u64,
    from_us: u64,
    to_us: u64,
}
impl PlayedSpans {
    pub fn record(&mut self, start: u64, len: u64, from_us: u64, to_us: u64) {
        if len != 0 {
            self.0.push_back(Span {
                start,
                len,
                from_us,
                to_us,
            });
        }
    }
    pub fn clear(&mut self) {
        self.0.clear()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn advance(&mut self, played: u64, rate: NonZeroU32, position: &mut u64) {
        while let Some(span) = self.0.front() {
            let n = played.saturating_sub(span.start);
            if n == 0 {
                break;
            }
            if n < span.len {
                let delta = u128::from(n) * 1_000_000 / u128::from(rate.get());
                *position = span
                    .from_us
                    .saturating_add(u64::try_from(delta).unwrap_or(u64::MAX));
                break;
            }
            *position = span.to_us;
            self.0.pop_front();
        }
    }
}
/// Retain the latest due frame and every future frame. Repeated indices
/// therefore keep the previous picture until another one actually arrives.
pub fn hold_due<T>(frames: &mut VecDeque<(u64, T)>, target: u64) {
    while frames.get(1).is_some_and(|(index, _)| *index <= target) {
        frames.pop_front();
    }
}
pub fn use_wall_time(has_audio: bool, has_picture: bool, eof: bool, drained: bool) -> bool {
    (!has_audio && (has_picture || eof)) || (eof && drained)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn device_gaps_are_not_media() {
        let mut q = PlayedSpans::default();
        let mut pos = 0;
        let hz = NonZeroU32::new(48000).unwrap();
        q.record(100, 480, 0, 10000);
        q.record(1000, 480, 10000, 20000);
        for (played, expected) in [
            (0, 0),
            (340, 5000),
            (580, 10000),
            (900, 10000),
            (1240, 15000),
            (1480, 20000),
        ] {
            q.advance(played, hz, &mut pos);
            assert_eq!(pos, expected)
        }
        assert!(q.is_empty());
        q.record(1600, 480, 0, 10000);
        q.clear();
        q.advance(2400, hz, &mut pos);
        assert_eq!(pos, 20000);
    }
    #[test]
    fn repeated_pts_and_gaps() {
        let mut next = None;
        for (pts, expected) in [
            (500000, 500000),
            (552000, 526000),
            (552000, 552000),
            (710000, 710000),
        ] {
            assert_eq!(align_pts(&mut next, pts, 1248, 48000, 1249), Some(expected))
        }
        assert_eq!(align_pts(&mut next, 0, 0, 0, 0), None);
    }
    #[test]
    fn hold_until_due() {
        let mut q = VecDeque::from([(3, 1), (6, 2), (7, 3)]);
        hold_due(&mut q, 5);
        assert_eq!(q.len(), 3);
        hold_due(&mut q, 6);
        assert_eq!(q[0], (6, 2));
        hold_due(&mut q, 20);
        assert_eq!(q.len(), 1);
        assert!(!use_wall_time(true, true, true, false));
        assert!(use_wall_time(true, true, true, true));
        assert!(!use_wall_time(false, false, false, false));
    }
}
