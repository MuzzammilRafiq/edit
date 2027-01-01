use edit_engine::{
    FrameRate,
    ffmpeg::av_graph,
    sequence::{Clip, Track},
};
use std::process::Command;

// Each fixture frame contains 1,600 samples. The short test pulse starts at
// 1.6 seconds. Decode real source streams and check every output byte.
fn render(track: &Track, video: bool) -> Vec<u8> {
    let graph = av_graph(
        track,
        FrameRate::new(30, 1).unwrap(),
        48_000.try_into().unwrap(),
    )
    .unwrap();
    let input = "testsrc2=size=96x54:rate=30:duration=3[out0];aevalsrc='if(between(t,1.6,1.7),0.25,0)':s=48000:d=3[out1]";
    let (label, sink, format) = if video {
        ("[picture]", "[sound]anullsink", "rawvideo")
    } else {
        ("[sound]", "[picture]nullsink", "s16le")
    };
    let run = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            input,
            "-filter_complex",
            &format!("{graph};{sink}"),
            "-map",
            label,
            "-f",
            format,
            "pipe:1",
        ])
        .output()
        .expect("FFmpeg on PATH");
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    run.stdout
}

#[test]
fn ripple_matches_every_source_picture_and_audio_sample() {
    let before = Track::new([90], vec![Clip::new(0, 0, 0..90, 1, 1).unwrap()]).unwrap();
    let after = before.splice(30..45, None).unwrap();
    for (video, stride) in [(true, 96 * 54 * 3 / 2), (false, 1600 * 2)] {
        let original = render(&before, video);
        let edited = render(&after, video);
        assert_eq!(original.len(), 90 * stride);
        assert_eq!(edited.len(), 75 * stride);
        assert!(edited[..30 * stride] == original[..30 * stride]);
        assert!(edited[30 * stride..] == original[45 * stride..]);
        if !video {
            let first = edited
                .as_chunks::<2>()
                .0
                .iter()
                .position(|s| *s != [0, 0])
                .unwrap();
            assert_eq!(first, 52_800);
        }
    }
}

#[test]
fn unsupported_speeds_fail_before_rendering() {
    let track = Track::new([20], vec![Clip::new(0, 0, 0..20, -1, 1).unwrap()]).unwrap();
    assert!(
        av_graph(
            &track,
            FrameRate::new(30, 1).unwrap(),
            48_000.try_into().unwrap()
        )
        .is_err()
    );
}
