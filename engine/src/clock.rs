use std::{num::NonZeroU32, ops::Range};

const SECOND: u128 = 1_000_000_000;

/// Rational frames per second, with at least one nanosecond per picture.
/// Port of CompRate using Rust's native wide integers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameRate {
    num: u32,
    den: u32,
}

impl FrameRate {
    pub fn new(num: u32, den: u32) -> Option<Self> {
        (num != 0 && num as u128 <= den as u128 * SECOND).then_some(Self { num, den })
    }

    fn period_numerator(self) -> u128 {
        self.den as u128 * SECOND
    }

    /// Floor only at the destination. Never accumulate rounded frame steps.
    pub fn frame_ns(self, frame: u64) -> Option<u64> {
        (frame as u128 * self.period_numerator() / self.num as u128)
            .try_into()
            .ok()
    }

    /// Inverse of the floored boundary, including at fractional frame rates.
    pub fn frame_at(self, ns: u64) -> u64 {
        (((ns as u128 + 1) * self.num as u128 - 1) / self.period_numerator()) as u64
    }

    /// First frame starting at or after a cut. Zero duration gives zero frames.
    pub fn cut_frame(self, ns: u64) -> u64 {
        (ns as u128 * self.num as u128).div_ceil(self.period_numerator()) as u64
    }

    /// Direct conversion avoids rounding to nanoseconds and then to audio samples.
    pub fn audio_sample(self, frame: u64, hz: NonZeroU32) -> Option<u64> {
        (frame as u128 * self.den as u128 * hz.get() as u128 / self.num as u128)
            .try_into()
            .ok()
    }
}

/// An absolute output interval [start, end), including when rendering just a join.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Window(Range<u64>);

impl Window {
    pub fn new(range: Range<u64>, total: u64) -> Option<Self> {
        (!range.is_empty() && range.end <= total).then_some(Self(range))
    }

    pub fn frames(&self) -> Range<u64> {
        self.0.clone()
    }

    pub fn audio(&self, rate: FrameRate, hz: NonZeroU32) -> Option<Range<u64>> {
        Some(rate.audio_sample(self.0.start, hz)?..rate.audio_sample(self.0.end, hz)?)
    }

    /// Partition on groups of pictures. No empty jobs when workers outnumber groups.
    pub fn chunks(
        &self,
        group: NonZeroU32,
        workers: NonZeroU32,
    ) -> impl Iterator<Item = Window> + '_ {
        let size = group.get() as u64;
        let groups = (self.0.end - self.0.start).div_ceil(size);
        let count = groups.min(workers.get() as u64);
        let edge = move |i: u64| {
            let group_index = (i as u128 * groups as u128 / count as u128) as u64;
            if group_index == groups {
                self.0.end
            } else {
                self.0.start + group_index * size
            }
        };
        (0..count).map(move |i| Window(edge(i)..edge(i + 1)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn broadcast_boundaries_round_trip_after_a_day() {
        for (base, last, time) in [
            (24, 2_071_528, 86_399_980_333_333),
            (30, 2_589_410, 86_399_980_333_333),
            (60, 5_178_821, 86_399_997_016_666),
            (120, 10_357_642, 86_399_997_016_666),
        ] {
            let rate = FrameRate::new(base * 1000, 1001).unwrap();
            assert_eq!(rate.frame_at(86_400_000_000_000), last);
            assert_eq!(rate.frame_ns(last), Some(time));
            for f in last - 512..last + 512 {
                let stamp = rate.frame_ns(f).unwrap();
                assert_eq!(rate.frame_at(stamp - 1), f - 1);
                assert_eq!(rate.frame_at(stamp), f);
                assert_eq!(rate.cut_frame(stamp), f);
                assert_eq!(rate.cut_frame(stamp + 1), f + 1);
            }
        }
    }

    #[test]
    fn invalid_and_extreme_rates() {
        for (n, d) in [(0, 1), (1, 0), (1_000_000_001, 1)] {
            assert!(FrameRate::new(n, d).is_none());
        }
        let rate = FrameRate::new(u32::MAX, u32::MAX - 1).unwrap();
        let last = rate.frame_at(u64::MAX);
        assert_eq!(rate.frame_ns(last), Some(18_446_744_073_705_032_702));
        assert_eq!(rate.frame_ns(last + 1), None);
        let nano = FrameRate::new(1_000_000_000, 1).unwrap();
        assert_eq!(nano.frame_at(u64::MAX), u64::MAX);
    }

    #[test]
    fn adjacent_chunks_have_no_picture_or_audio_gaps() {
        let rate = FrameRate::new(30_000, 1001).unwrap();
        let hz = NonZeroU32::new(48_000).unwrap();
        let span = Window::new(19..457, 500).unwrap();
        for workers in [1, 5, 32] {
            let parts = span
                .chunks(30.try_into().unwrap(), workers.try_into().unwrap())
                .collect::<Vec<_>>();
            assert!(parts.iter().flat_map(Window::frames).eq(span.frames()));
            assert!(
                parts
                    .iter()
                    .flat_map(|p| p.audio(rate, hz).unwrap())
                    .eq(span.audio(rate, hz).unwrap())
            );
        }
        assert!(Window::new(3..3, 4).is_none());
        assert!(Window::new(0..5, 4).is_none());
    }
}
