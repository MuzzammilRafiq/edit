//! Experimental. Films do not use this yet, see `Clip` and `Track` in cli/src/plan.rs.
//! Non-destructive clip placement and lookup adapted from Bloodshot's
//! edit/sequence.blood and edit/ops.blood. Tracks are independent values.
//! Use the same track for picture and sound when they must move together.

use std::{ops::Range, sync::Arc};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Empty,
    Speed,
    FractionalEnd,
    Overflow,
    Overlap,
    Source,
    Range,
}

/// A clip refers to an immutable source. A speed of -3/2 reads backward
/// by 1.5 source frames for each output frame.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Clip {
    source: usize,
    at: u64,
    ticks: Range<u64>,
    step: i32,
    scale: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Hit {
    pub clip: usize,
    pub source: usize,
    pub local_frame: u64,
    pub ticks: u64,
    pub scale: u32,
}

impl Hit {
    pub fn picture(self) -> u64 {
        self.ticks / self.scale as u64
    }
}

impl Clip {
    pub fn new(
        source: usize,
        at: u64,
        frames: Range<u64>,
        step: i32,
        scale: u32,
    ) -> Result<Self, Error> {
        if step == 0 || scale == 0 {
            return Err(Error::Speed);
        }
        if frames.is_empty() {
            return Err(Error::Empty);
        }
        let tick = |f: u64| f.checked_mul(scale as u64).ok_or(Error::Overflow);
        let ticks = tick(frames.start)?..tick(frames.end)?;
        if !(ticks.end - ticks.start).is_multiple_of(step.unsigned_abs() as u64) {
            return Err(Error::FractionalEnd);
        }
        let clip = Self {
            source,
            at,
            ticks,
            step,
            scale,
        };
        at.checked_add(clip.len_frames()).ok_or(Error::Overflow)?;
        Ok(clip)
    }

    pub fn source(&self) -> usize {
        self.source
    }
    pub fn start(&self) -> u64 {
        self.at
    }
    pub fn end(&self) -> u64 {
        self.at + self.len_frames()
    }
    pub fn source_ticks(&self) -> Range<u64> {
        self.ticks.clone()
    }
    pub fn speed(&self) -> (i32, u32) {
        (self.step, self.scale)
    }
    fn stride(&self) -> u64 {
        self.step.unsigned_abs() as u64
    }
    fn len_frames(&self) -> u64 {
        (self.ticks.end - self.ticks.start) / self.stride()
    }

    // Restrict a clip in output time. For reverse, trimming the head shortens
    // the high end of the source interval. Keep fractional ticks at a split.
    fn slice(&self, keep: Range<u64>, at: u64) -> Self {
        let head = (keep.start - self.at) * self.stride();
        let tail = (self.end() - keep.end) * self.stride();
        let (low, high) = if self.step > 0 {
            (head, tail)
        } else {
            (tail, head)
        };
        Self {
            at,
            ticks: self.ticks.start + low..self.ticks.end - high,
            ..self.clone()
        }
    }
}

#[derive(Clone, Debug)]
pub struct Track {
    source_lengths: Arc<[u64]>,
    clips: Vec<Clip>,
}

impl Track {
    pub fn new(lengths: impl Into<Arc<[u64]>>, clips: Vec<Clip>) -> Result<Self, Error> {
        let source_lengths = lengths.into();
        let mut end = 0;
        for clip in &clips {
            if clip.at < end {
                return Err(Error::Overlap);
            }
            let length = source_lengths.get(clip.source).ok_or(Error::Source)?;
            if (clip.ticks.end - 1) / clip.scale as u64 >= *length {
                return Err(Error::Source);
            }
            end = clip.end();
        }
        Ok(Self {
            source_lengths,
            clips,
        })
    }

    pub fn clips(&self) -> &[Clip] {
        &self.clips
    }
    pub fn duration(&self) -> u64 {
        self.clips.last().map_or(0, Clip::end)
    }

    pub fn resolve(&self, frame: u64) -> Option<Hit> {
        let clip = self
            .clips
            .partition_point(|c| c.at <= frame)
            .checked_sub(1)?;
        let c = &self.clips[clip];
        if frame >= c.end() {
            return None;
        }
        let local_frame = frame - c.at;
        let ticks = if c.step > 0 {
            c.ticks.start + local_frame * c.stride()
        } else {
            c.ticks.end - (local_frame + 1) * c.stride()
        };
        Some(Hit {
            clip,
            source: c.source,
            local_frame,
            ticks,
            scale: c.scale,
        })
    }

    /// Build a new snapshot, retaining the original for undo or in-flight renders.
    /// Empty replacement closes the interval. An empty interval inserts at a cut.
    pub fn splice(&self, range: Range<u64>, replacement: Option<Clip>) -> Result<Self, Error> {
        if range.start > range.end || range.end > self.duration() {
            return Err(Error::Range);
        }
        let mut out = Vec::with_capacity(self.clips.len() + 2);
        let mut pending = replacement.map(|mut c| {
            c.at = range.start;
            c
        });
        let next = range
            .start
            .checked_add(pending.as_ref().map_or(0, Clip::len_frames))
            .ok_or(Error::Overflow)?;
        (self.duration() - range.end)
            .checked_add(next)
            .ok_or(Error::Overflow)?;
        for clip in &self.clips {
            if clip.end() <= range.start {
                out.push(clip.clone());
                continue;
            }
            if clip.at < range.start {
                out.push(clip.slice(clip.at..range.start, clip.at))
            }
            out.extend(pending.take());
            if clip.end() > range.end {
                let start = clip.at.max(range.end);
                out.push(clip.slice(start..clip.end(), next + (start - range.end)));
            }
        }
        out.extend(pending);
        Self::new(self.source_lengths.clone(), out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ripple_keeps_old_snapshot_and_source_identity() {
        let before = Track::new([90], vec![Clip::new(0, 0, 0..90, 1, 1).unwrap()]).unwrap();
        let after = before.splice(30..45, None).unwrap();
        assert_eq!(after.duration(), 75);
        assert_eq!(before.resolve(30).unwrap().picture(), 30);
        assert_eq!(after.resolve(29).unwrap().picture(), 29);
        assert_eq!(after.resolve(30).unwrap().picture(), 45);
        assert_eq!(after.resolve(30).unwrap().local_frame, 0);
        assert_eq!(after.resolve(74).unwrap().picture(), 89);
        assert_eq!(after.resolve(75), None);
    }
    #[test]
    fn reverse_keeps_subframe_precision_across_split() {
        let t = Track::new([16], vec![Clip::new(0, 1, 10..16, -3, 2).unwrap()]).unwrap();
        let split = t.splice(2..2, None).unwrap();
        assert!(split.resolve(0).is_none());
        assert!(split.resolve(5).is_none());
        for (i, tick) in [29, 26, 23, 20].into_iter().enumerate() {
            let hit = split.resolve(i as u64 + 1).unwrap();
            assert_eq!((hit.ticks, hit.scale), (tick, 2));
        }
        let cut = t.splice(2..4, None).unwrap();
        assert_eq!(cut.resolve(2).unwrap().ticks, 20);
    }
    #[test]
    fn insert_and_replace_preserve_gaps() {
        let a = Clip::new(0, 0, 0..5, 1, 1).unwrap();
        let b = Clip::new(1, 7, 0..3, 1, 1).unwrap();
        let track = Track::new([5, 3], vec![a, b.clone()]).unwrap();
        let inserted = track.splice(2..2, Some(b.clone())).unwrap();
        assert_eq!(inserted.duration(), 13);
        assert_eq!(inserted.resolve(2).unwrap().source, 1);
        assert_eq!(inserted.resolve(5).unwrap().picture(), 2);
        assert!(inserted.resolve(8).is_none());
        let replaced = track.splice(4..7, Some(b)).unwrap();
        assert_eq!(replaced.duration(), 10);
        assert_eq!(replaced.resolve(7).unwrap().picture(), 0);
    }
    #[test]
    fn invalid_ranges_and_sources_are_rejected() {
        assert_eq!(Clip::new(0, 0, 0..5, 2, 1), Err(Error::FractionalEnd));
        assert_eq!(Clip::new(0, 0, 0..1, 0, 1), Err(Error::Speed));
        let c = Clip::new(0, 0, 0..5, 1, 1).unwrap();
        assert_eq!(Track::new([4], vec![c.clone()]).unwrap_err(), Error::Source);
        assert_eq!(
            Track::new([5], vec![c.clone(), c]).unwrap_err(),
            Error::Overlap
        );
    }
}
