//! Experimental. The film CLI builds its own filters in cli/src/audio.rs.
//! Lower a continuous, normal-speed A/V track to FFmpeg's filter language.
//! Each source index refers to a matching FFmpeg input (video 0 and audio 0).
//! Inputs must already share the frame grid, audio rate, geometry and layout.
use crate::{FrameRate, sequence::Track};
use std::{fmt::Write, num::NonZeroU32};

/// Generate a filter graph with outputs [picture] and [sound]. Callers own
/// paths, codecs, output settings and process execution. No shell is involved.
pub fn av_graph(track: &Track, rate: FrameRate, hz: NonZeroU32) -> Result<String, &'static str> {
    let mut graph = String::new();
    let mut video = String::new();
    let mut audio = String::new();
    let mut at = 0;
    let count = track.clips().len();
    if count == 0 {
        return Err("empty track");
    }
    for (i, c) in track.clips().iter().enumerate() {
        if c.start() != at || c.speed() != (1, 1) {
            return Err("expected a continuous normal-speed track");
        }
        let src = c.source();
        let frames = c.source_ticks();
        let (first, end) = (frames.start, frames.end);
        let sample = |frame| rate.audio_sample(frame, hz).ok_or("sample overflow");
        let a = sample(first)?;
        // Audio lengths follow the output boundaries, avoiding accumulated
        // one-sample rounding errors at fractional frame rates.
        let n = sample(c.end())? - sample(at)?;
        if n == 0 {
            return Err("clip shorter than one audio sample");
        }
        let b = sample(end)?;
        if b <= a {
            return Err("no source samples in clip");
        }
        write!(
            graph,
            "[{src}:v:0]trim=start_frame={first}:end_frame={end},setpts=PTS-STARTPTS[v{i}];"
        )
        .unwrap();
        write!(
            graph,
            "[{src}:a:0]atrim=start_sample={a}:end_sample={b},asetpts=PTS-STARTPTS,"
        )
        .unwrap();
        if n > b - a {
            graph.push_str("apad=pad_len=1,");
        }
        write!(graph, "atrim=end_sample={n}[a{i}];").unwrap();
        write!(video, "[v{i}]").unwrap();
        write!(audio, "[a{i}]").unwrap();
        at = c.end();
    }
    write!(
        graph,
        "{video}concat=n={count}:v=1:a=0[picture];{audio}concat=n={count}:v=0:a=1[sound]"
    )
    .unwrap();
    Ok(graph)
}
