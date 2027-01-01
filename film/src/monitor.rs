//! Read-only details for the exact revision or excerpt being watched.
use crate::{Film, media::Assets};
use serde_json::{Value, json};
use std::collections::BTreeSet;

pub fn details(plan: &Film, media: &Assets, [start, end]: [u64; 2]) -> Value {
    let overlaps = |a, b| a < end && b > start;
    let mut video = BTreeSet::new();
    let mut audio = BTreeSet::new();
    let mut scenes = Vec::new();
    let mut layers = Vec::new();
    let mut sounds = Vec::new();
    // All intervals use the preview clock, including cuts through the middle of a layer.
    let mut sound = |id: &str, asset, a: u64, b: u64| {
        if overlaps(a, b) {
            audio.insert(asset);
            sounds.push(json!({
                "id": id, "file": plan.assets[asset].file,
                "start": a.saturating_sub(start), "end": b.min(end) - start,
            }));
        }
    };
    for scene in plan.all_scenes() {
        if overlaps(scene.start, scene.end)
            && let Some(clip) = &scene.clip
            && !clip.muted
            && media.audio.contains(&clip.asset)
        {
            sound(&scene.id, &clip.asset, scene.start, scene.end);
        }
    }
    if let Some(asset) = &plan.soundtrack {
        sound("soundtrack", asset, 0, plan.frames);
    }
    for track in &plan.audio {
        sound(
            &track.asset,
            &track.asset,
            track.at,
            track.at + track.frames,
        );
    }
    for scene in &plan.scenes {
        if !overlaps(scene.start, scene.end) {
            continue;
        }
        let mut entry = json!({"id": scene.id, "start": scene.start.saturating_sub(start)});
        if let Some(clip) = &scene.clip
            && clip.visible
        {
            video.insert(&clip.asset);
            entry["clip"] = json!(plan.assets[&clip.asset].file);
        }
        scenes.push(entry);
    }
    for layer in &plan.layers {
        let scene = &layer.scene;
        if !overlaps(scene.start, scene.end) || layer.opacity == 0. {
            continue;
        }
        let mut entry = json!({
            "id": scene.id, "start": scene.start.saturating_sub(start),
            "end": scene.end.min(end) - start, "rect": layer.rect,
        });
        if let Some(clip) = layer.visible_clip() {
            video.insert(&clip.asset);
            entry["clip"] = json!(plan.assets[&clip.asset].file);
            if clip.fit == "contain" && scene.draw.is_none() {
                entry["contain"] = json!(media.dimensions.get(&clip.asset));
            }
        }
        layers.push(entry);
    }

    let mut assets = Vec::new();
    for (id, asset) in &plan.assets {
        let sound = audio.contains(id);
        // Drawing callbacks can choose any registered image or font at runtime.
        if !video.contains(id) && !sound && !matches!(asset.kind.as_str(), "image" | "font") {
            continue;
        }
        // A movie used solely for its audio belongs with other audio sources.
        let kind = if sound && !video.contains(id) {
            "audio"
        } else {
            &asset.kind
        };
        assets.push(json!({
            "file": asset.file,
            "kind": kind,
            "audio": sound,
            "soundtrack": plan.soundtrack.as_ref() == Some(id),
        }));
    }
    json!({
        "name": plan.name,
        "startFrame": start,
        "frames": end - start,
        "size": plan.size,
        "rate": plan.rate,
        "scenes": scenes,
        "layers": layers,
        "sounds": sounds,
        "assets": assets,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Clip, Scene, Track};

    #[test]
    fn excerpt_lists_only_overlapping_layer_sources() {
        let film = Film::new([160, 96], [24, 1])
            .asset("cam", "video", "cam.mp4")
            .scene(Scene::new("base", 30).draw(|_| Ok(())))
            .layer(crate::Layer::new("inset", 10, 10).clip(Clip::new("cam", 0)))
            .compile("test")
            .unwrap();
        let mut media = Assets::default();
        media.audio.insert("cam".into());
        for range in [[0, 10], [20, 30]] {
            assert_eq!(details(&film, &media, range)["assets"], json!([]));
        }
        let excerpt = details(&film, &media, [19, 21]);
        assert_eq!(excerpt["scenes"].as_array().unwrap().len(), 1);
        assert_eq!(excerpt["assets"][0]["kind"], "video");
        assert_eq!(excerpt["assets"][0]["audio"], true);
        assert_eq!(
            excerpt["layers"],
            json!([{
                "id":"inset", "start":0, "end":1, "clip":"cam.mp4", "rect":null, "contain":null
            }])
        );
        assert_eq!(
            excerpt["sounds"],
            json!([{
                "id":"inset", "start":0, "end":1, "file":"cam.mp4"
            }])
        );
    }

    #[test]
    fn excerpts_rebase_scenes_and_include_only_matching_video_and_sound() {
        let mut muted = Clip::new("cut", 0);
        muted.muted = true;
        let film = Film::new([1280, 720], [24, 1])
            .asset("cut", "video", "cut.mp4")
            .asset("intro", "video", "intro.mp4")
            .asset("music", "audio", "music.wav")
            .asset("voice", "audio", "voice.wav")
            .asset("unused", "audio", "unused.wav")
            .soundtrack("music")
            .audio(Track::new("voice", 20, 10))
            .scene(Scene::new("open", 10).clip(Clip::new("intro", 0)))
            .scene(Scene::new("middle", 10).clip(muted))
            .scene(Scene::new("close", 10).clip(Clip::new("cut", 0)))
            .compile("film")
            .unwrap();
        let mut media = Assets::default();
        media.audio.insert("cut".into());
        let cut = details(&film, &media, [12, 20]);
        assert_eq!(cut["assets"].as_array().unwrap().len(), 2);
        assert_eq!(cut["assets"][0]["audio"], false);
        assert_eq!(cut["assets"][1]["soundtrack"], true);
        let cut = details(&film, &media, [12, 21]);
        assert_eq!(
            cut["sounds"],
            json!([
                {"id":"close","file":"cut.mp4","start":8,"end":9},
                {"id":"soundtrack","file":"music.wav","start":0,"end":9},
                {"id":"voice","file":"voice.wav","start":8,"end":9}
            ])
        );
        assert_eq!(cut["startFrame"], 12);
        assert_eq!(cut["frames"], 9);
        assert_eq!(cut["scenes"][0]["start"], 0);
        assert_eq!(
            cut["scenes"][1],
            json!({"id":"close","start":8,"clip":"cut.mp4"})
        );
        assert_eq!(cut["assets"][0]["audio"], true);
        assert_eq!(cut["assets"][2]["file"], "voice.wav");
    }
}
