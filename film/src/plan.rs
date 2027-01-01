use anyhow::{Context, Result, ensure};
use edit_engine::FrameRate;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

pub fn identifier(s: &str) -> bool {
    s.starts_with(|c: char| c.is_ascii_alphanumeric())
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}

#[derive(Serialize)]
pub struct Asset {
    pub kind: String,
    pub file: String,
}

/// Volume and fades in seconds for a clip or an audio layer.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Sound {
    pub volume: f64,
    pub fade_in: f64,
    pub fade_out: f64,
}

/// Footage for one scene or layer. `from` is the first source frame, counted at the film
/// rate, for both the picture and its sound.
#[derive(Serialize)]
pub struct Clip {
    pub asset: String,
    pub from: u64,
    #[serde(flatten)]
    pub sound: Sound,
    pub speed: f64,
    pub muted: bool,
    pub visible: bool,
    pub fit: String,
}

#[derive(Serialize)]
pub struct Scene {
    #[serde(skip)]
    pub draw: Option<fn(&crate::Frame) -> Result<()>>,
    pub id: String,
    pub frames: u64,
    pub start: u64,
    pub end: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clip: Option<Clip>,
}

/// A clip, drawing, or both, timed independently of the base cuts.
#[derive(Serialize)]
pub struct Layer {
    #[serde(flatten)]
    pub scene: Scene,
    /// Position and size in film pixels. Defaults to the entire picture.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rect: Option<[u32; 4]>,
    pub opacity: f64,
}

impl Layer {
    pub fn new(id: &str, at: u64, frames: u64) -> Self {
        Self {
            scene: Scene {
                start: at,
                ..Scene::new(id, frames)
            },
            rect: None,
            opacity: 1.,
        }
    }

    pub fn clip(mut self, clip: Clip) -> Self {
        self.scene.clip = Some(clip);
        self
    }

    pub fn draw(mut self, draw: fn(&crate::Frame) -> Result<()>) -> Self {
        self.scene.draw = Some(draw);
        self
    }

    pub fn rect(mut self, rect: [u32; 4]) -> Self {
        self.rect = Some(rect);
        self
    }

    pub fn opacity(mut self, opacity: f64) -> Self {
        self.opacity = opacity;
        self
    }

    pub(crate) fn visible_clip(&self) -> Option<&Clip> {
        self.scene
            .clip
            .as_ref()
            .filter(|c| c.visible && self.opacity > 0.)
    }
}

/// One interval with a constant base scene and stack of visible layers.
/// Indices retain declaration order even when layers start out of order.
pub(crate) struct Span {
    pub start: u64,
    pub end: u64,
    pub scene: usize,
    pub layers: Vec<usize>,
    pub video_layers: usize,
}

/// An extra audio layer placed at a film frame.
#[derive(Serialize)]
pub struct Track {
    pub asset: String,
    pub from: u64,
    #[serde(flatten)]
    pub sound: Sound,
    pub at: u64,
    pub frames: u64,
}

/// Exported to film code as `Film`. `compile` validates it and fills in scene
/// start and end frames.
#[derive(Serialize)]
pub struct Plan {
    pub name: String,
    pub size: [u32; 2],
    pub rate: [u32; 2],
    pub assets: BTreeMap<String, Asset>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub soundtrack: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub audio: Vec<Track>,
    pub scenes: Vec<Scene>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub layers: Vec<Layer>,
    #[serde(skip)]
    pub(crate) spans: Vec<Span>,
    pub frames: u64,
}

impl Plan {
    pub fn compile(mut self, name: &str) -> Result<Self> {
        self.name = name.into();
        self.frames = 0;
        ensure!(
            self.size.iter().all(|n| *n >= 4 && n % 2 == 0),
            "Expected even dimensions of at least 4 pixels"
        );
        let rate = FrameRate::new(self.rate[0], self.rate[1]).context("Invalid frame rate")?;
        for (id, a) in &self.assets {
            ensure!(
                identifier(id)
                    && !a.file.is_empty()
                    && matches!(a.kind.as_str(), "audio" | "video" | "image" | "font"),
                "Invalid asset {id}"
            );
        }
        let kind = |id: &str| self.assets.get(id).map(|a| a.kind.as_str());
        if let Some(id) = &self.soundtrack {
            ensure!(
                matches!(kind(id), Some("audio" | "video")),
                "Invalid soundtrack {id}"
            );
        }
        let validate = |asset: &str, from: u64, s: &Sound| -> Result<()> {
            ensure!(
                matches!(kind(asset), Some("audio" | "video"))
                    && s.volume.is_finite()
                    && s.fade_in.is_finite()
                    && s.fade_out.is_finite()
                    && s.volume >= 0.
                    && s.fade_in >= 0.
                    && s.fade_out >= 0.
                    && from < 1 << 53,
                "Invalid audio or clip settings for {asset}"
            );
            Ok(())
        };
        ensure!(!self.scenes.is_empty(), "Expected at least one scene");
        for s in &mut self.scenes {
            s.start = self.frames;
            self.frames = self
                .frames
                .checked_add(s.frames)
                .context("Too many frames")?;
            ensure!(
                self.frames < 1 << 53 && rate.frame_ns(self.frames).is_some(),
                "Movie exceeds frame clock"
            );
            s.end = self.frames;
        }
        let [width, height] = self.size;
        for layer in &mut self.layers {
            let s = &mut layer.scene;
            ensure!(
                s.start < self.frames && s.frames <= self.frames - s.start,
                "Layer {} extends outside the film",
                s.id
            );
            s.end = s.start + s.frames;
            ensure!(
                (0.0..=1.0).contains(&layer.opacity),
                "Invalid opacity in {}",
                s.id
            );
            if let Some([x, y, w, h]) = layer.rect {
                ensure!(
                    w > 0 && h > 0 && x < width && y < height && w <= width - x && h <= height - y,
                    "Invalid layer rectangle in {}",
                    s.id
                );
            }
        }
        let mut ids = BTreeSet::new();
        for s in self.all_scenes() {
            ensure!(
                identifier(&s.id) && ids.insert(&s.id) && s.frames > 0,
                "Invalid or duplicate scene {}",
                s.id
            );
            ensure!(
                s.draw.is_some() || s.clip.as_ref().is_some_and(|c| c.visible),
                "Scene {} needs a visible clip or draw function",
                s.id
            );
            if let Some(c) = &s.clip {
                validate(&c.asset, c.from, &c.sound)?;
                ensure!(
                    kind(&c.asset) == Some("video")
                        && (0.05..=100.).contains(&c.speed)
                        && matches!(c.fit.as_str(), "contain" | "cover" | "fill"),
                    "Invalid clip in {} (expected video, speed 0.05–100, and contain, cover or fill)",
                    s.id
                );
            }
        }
        for t in &self.audio {
            validate(&t.asset, t.from, &t.sound)?;
            ensure!(t.at < self.frames, "Audio starts beyond film");
            ensure!(
                t.frames > 0 && t.frames <= self.frames - t.at,
                "Invalid audio duration"
            );
        }
        self.spans = self.schedule();
        Ok(self)
    }

    pub(crate) fn all_scenes(&self) -> impl Iterator<Item = &Scene> {
        self.scenes
            .iter()
            .chain(self.layers.iter().map(|l| &l.scene))
    }

    // Split only at edits, never allocate a table per frame. A seek uses the same
    // schedule as a linear render, with no mutable playhead or scan of past layers.
    fn schedule(&self) -> Vec<Span> {
        let mut changes = BTreeMap::<u64, Vec<(usize, bool)>>::new();
        for (i, layer) in self.layers.iter().enumerate() {
            if layer.opacity > 0. {
                changes
                    .entry(layer.scene.start)
                    .or_default()
                    .push((i, true));
                changes.entry(layer.scene.end).or_default().push((i, false));
            }
        }
        let mut changes = changes.into_iter().peekable();
        let mut active = BTreeSet::new();
        let mut spans = Vec::with_capacity(self.scenes.len());
        for (scene, base) in self.scenes.iter().enumerate() {
            let mut start = base.start;
            while start < base.end {
                if changes.peek().is_some_and(|(at, _)| *at == start) {
                    for (i, add) in changes.next().unwrap().1 {
                        if add {
                            active.insert(i);
                        } else {
                            active.remove(&i);
                        }
                    }
                }
                let end = changes.peek().map_or(base.end, |(at, _)| base.end.min(*at));
                spans.push(Span {
                    start,
                    end,
                    scene,
                    layers: active.iter().copied().collect(),
                    video_layers: active
                        .iter()
                        .filter(|&&i| self.layers[i].visible_clip().is_some())
                        .count(),
                });
                start = end;
            }
        }
        spans
    }

    pub(crate) fn span(&self, frame: u64) -> &Span {
        &self.spans[self.spans.partition_point(|s| s.end <= frame)]
    }

    pub fn range(&self, flag: &str) -> Result<[u64; 2]> {
        if flag.is_empty() {
            return Ok([0, self.frames]);
        }
        if let Some(id) = flag.strip_prefix("--scene=") {
            let scene = self
                .scenes
                .iter()
                .find(|s| s.id == id)
                .context("Unknown scene")?;
            return Ok([scene.start, scene.end]);
        }
        let (a, b) = flag
            .strip_prefix("--range=")
            .and_then(|s| s.split_once(':'))
            .context("Expected --range=START:END")?;
        let (a, b) = (a.parse()?, b.parse()?);
        ensure!(a < b && b <= self.frames, "Range outside film");
        Ok([a, b])
    }

    pub fn stills(&self, flag: &str) -> Result<BTreeSet<u64>> {
        let mut frames = BTreeSet::new();
        if let Some(list) = flag.strip_prefix("--at=") {
            for token in list.split(',') {
                let i = token.parse()?;
                ensure!(i < self.frames, "Frame outside film");
                frames.insert(i);
            }
        } else {
            let mut pick = |a, b| {
                frames.extend([a, (a + b) / 2, b - 1]);
            };
            if flag.is_empty() {
                for s in self.all_scenes() {
                    pick(s.start, s.end)
                }
            } else {
                let [a, b] = self.range(flag)?;
                pick(a, b);
            }
        }
        Ok(frames)
    }
}

impl Plan {
    pub fn new(size: [u32; 2], rate: [u32; 2]) -> Self {
        Self {
            name: String::new(),
            size,
            rate,
            assets: BTreeMap::new(),
            scenes: vec![],
            layers: vec![],
            spans: vec![],
            audio: vec![],
            soundtrack: None,
            frames: 0,
        }
    }
    pub fn asset(mut self, id: &str, kind: &str, file: &str) -> Self {
        self.assets.insert(
            id.into(),
            Asset {
                kind: kind.into(),
                file: file.into(),
            },
        );
        self
    }
    pub fn soundtrack(mut self, asset: &str) -> Self {
        self.soundtrack = Some(asset.to_owned());
        self
    }
    pub fn audio(mut self, track: Track) -> Self {
        self.audio.push(track);
        self
    }
    pub fn layer(mut self, layer: Layer) -> Self {
        self.layers.push(layer);
        self
    }
    pub fn scene(mut self, scene: Scene) -> Self {
        self.scenes.push(scene);
        self
    }
}
impl Track {
    pub fn new(asset: &str, at: u64, frames: u64) -> Self {
        Self {
            asset: asset.into(),
            from: 0,
            sound: Sound::default(),
            at,
            frames,
        }
    }
}
impl Scene {
    pub fn new(id: &str, frames: u64) -> Self {
        Self {
            id: id.into(),
            frames,
            start: 0,
            end: 0,
            clip: None,
            draw: None,
        }
    }
    pub fn draw(mut self, draw: fn(&crate::Frame) -> Result<()>) -> Self {
        self.draw = Some(draw);
        self
    }
    pub fn clip(mut self, clip: Clip) -> Self {
        self.clip = Some(clip);
        self
    }
}
impl Default for Sound {
    fn default() -> Self {
        Self {
            volume: 1.,
            fade_in: 0.,
            fade_out: 0.,
        }
    }
}
impl Clip {
    pub fn new(asset: &str, from: u64) -> Self {
        Self {
            asset: asset.into(),
            from,
            sound: Sound::default(),
            speed: 1.,
            muted: false,
            visible: true,
            fit: "contain".into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn short(intro: u64) -> Plan {
        Plan::new([640, 360], [24, 1])
            .asset("v", "video", "v.mp4")
            .asset("bgm", "audio", "bgm.wav")
            .scene(Scene::new("intro", intro).clip(Clip::new("v", 0)))
            .scene(Scene::new("interview", 48).draw(|_| Ok(())))
    }

    #[test]
    fn downstream_starts_and_excerpts_follow_scene_durations() {
        let film = short(12).compile("short").unwrap();
        assert_eq!(film.frames, 60);
        assert_eq!(film.range("--scene=interview").unwrap(), [12, 60]);
        assert_eq!(film.range("--range=10:15").unwrap(), [10, 15]);
        let longer = short(18).compile("short").unwrap();
        assert_eq!(longer.range("--scene=interview").unwrap(), [18, 66]);
        assert_eq!(longer.stills("--at=2,1,2").unwrap(), BTreeSet::from([1, 2]));
        for flag in [
            "--scene=missing",
            "--range=10:10",
            "--range=10:61",
            "--range=-1:7",
            "--unknown",
        ] {
            assert!(film.range(flag).is_err(), "{flag}");
        }
    }

    #[test]
    fn layers_are_timed_independently_and_keep_painter_order() {
        let film = short(12)
            .layer(Layer::new("camera", 10, 11).clip(Clip::new("v", 22)))
            .layer(Layer::new("title", 4, 10).draw(|_| Ok(())))
            .layer(
                Layer::new("hidden", 0, 60)
                    .draw(|_| unreachable!())
                    .opacity(0.),
            )
            .layer(Layer::new("last", 59, 1).draw(|_| Ok(())))
            .compile("layers")
            .unwrap();
        assert_eq!(film.frames, 60);
        assert!(film.span(0).layers.is_empty());
        assert_eq!(film.span(4).layers, [1]);
        assert_eq!(film.span(10).layers, [0, 1]);
        assert_eq!(film.span(11).scene, 0);
        assert_eq!(film.span(12).scene, 1);
        assert_eq!(film.span(12).layers, [0, 1]);
        assert_eq!(film.span(14).layers, [0]);
        assert_eq!(film.span(20).video_layers, 1);
        assert_eq!(film.span(21).video_layers, 0);
        assert_eq!(film.span(59).layers, [3]);
        assert_eq!(film.range("--scene=interview").unwrap(), [12, 60]);
        assert!(film.stills("").unwrap().contains(&13));
        assert!(serde_json::to_value(&film).unwrap().get("spans").is_none());
    }

    #[test]
    fn layer_validation_includes_bounds_and_clip_settings() {
        let layer = || Layer::new("pip", 1, 59).clip(Clip::new("v", 0));
        for bad in [
            Layer::new("empty", 0, 1),
            Layer::new("intro", 1, 1).draw(|_| Ok(())),
            Layer::new("late", u64::MAX, 3).draw(|_| Ok(())),
            Layer::new("long", 1, u64::MAX).draw(|_| Ok(())),
            Layer::new("zero", 0, 0).draw(|_| Ok(())),
            layer().opacity(f64::NAN),
            layer().opacity(1.1),
            layer().rect([640, 0, 1, 1]),
            layer().rect([0, 0, 0, 1]),
            layer().rect([1, 0, u32::MAX, 1]),
            layer().clip(Clip::new("bgm", 0)),
        ] {
            assert!(short(12).layer(bad).compile("film").is_err());
        }
    }

    #[test]
    fn rejects_invalid_formats_scenes_clips_and_audio() {
        let invalid = |change: fn(&mut Plan)| {
            let mut p = short(12);
            change(&mut p);
            assert!(p.compile("short").is_err());
        };
        invalid(|p| p.size = [641, 360]);
        invalid(|p| p.rate = [24, 0]);
        invalid(|p| p.scenes.clear());
        invalid(|p| p.scenes[0].frames = 0);
        invalid(|p| p.scenes[1].id = "intro".into());
        invalid(|p| p.scenes[1].draw = None);
        invalid(|p| p.soundtrack = Some("missing".into()));
        invalid(|p| p.scenes[0].clip = Some(Clip::new("missing", 0)));
        invalid(|p| p.scenes[0].clip.as_mut().unwrap().speed = 0.);
        invalid(|p| {
            p.scenes[0].frames = 1;
            p.scenes[0].clip.as_mut().unwrap().speed = f64::MAX;
        });
        invalid(|p| {
            p.audio.push(Track::new("bgm", 60, 1));
        });
        invalid(|p| {
            p.audio.push(Track::new("bgm", 40, 25));
        });
    }
}
