//! Native Cairo stage with in-process libav decoding, surface reuse, and direct NV12/YUV paths.
mod layers;

use crate::{
    Film,
    libav::{ColorConv, Decoder as LibavDecoder, PixFmt},
    media::Assets,
    motion,
    proxy::Proxies,
    state::Build,
};
use anyhow::{Context, Result, ensure};
use cairo::{Antialias, Filter, FontFace, Format, ImageSurface, Operator};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, HashMap},
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

type CliKey = (Option<usize>, PathBuf, [u32; 2]);

struct CliDecoder {
    process: crate::ffmpeg::Process,
    next: u64,
    last: Option<ImageSurface>,
}

struct LibavSlot {
    decoder: LibavDecoder,
    last_idx: u64,
}

#[derive(Hash, PartialEq, Eq)]
struct LibavKey {
    path: PathBuf,
    width: u32,
    height: u32,
    fmt: i32,
    fast: bool,
}

/// Pre-decoded static image bytes shared read-only across worker Stages.
#[derive(Default)]
pub struct DecodedImages {
    items: HashMap<String, (i32, i32, i32, Vec<u8>)>,
}

impl DecodedImages {
    pub fn load(plan: &Film, assets: &Assets) -> Result<Self> {
        let mut items = HashMap::new();
        for (id, asset) in &plan.assets {
            if asset.kind == "image" {
                let path = &assets.files[id];
                let decoded = decode_image_bytes(path).with_context(|| format!("Image {id}"))?;
                items.insert(id.clone(), decoded);
            }
        }
        Ok(Self { items })
    }
}

fn decode_image_bytes(path: &Path) -> Result<(i32, i32, i32, Vec<u8>)> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ext == "svg" {
        let tree = resvg::usvg::Tree::from_data(&std::fs::read(path)?, &Default::default())?;
        let size = tree.size().to_int_size();
        let mut pixels = resvg::tiny_skia::Pixmap::new(size.width(), size.height())
            .context("Invalid SVG dimensions")?;
        resvg::render(&tree, Default::default(), &mut pixels.as_mut());
        let mut bytes = pixels.take();
        for p in bytes.as_chunks_mut::<4>().0 {
            p.swap(0, 2);
        }
        let w = size.width() as i32;
        let h = size.height() as i32;
        return Ok((w, h, w * 4, bytes));
    }
    let mut surface = if ext == "png" {
        let mut file = File::open(path)?;
        ImageSurface::create_from_png(&mut file)?
    } else {
        let png = Command::new("ffmpeg")
            .args(["-v", "error", "-nostdin", "-i"])
            .arg(path)
            .args(["-frames:v", "1", "-f", "image2pipe", "-c:v", "png", "-"])
            .output()?;
        ensure!(
            png.status.success(),
            "Image decode failed: {}",
            path.display()
        );
        ImageSurface::create_from_png(&mut png.stdout.as_slice())?
    };
    let w = surface.width();
    let h = surface.height();
    let stride = surface.stride();
    let bytes = surface.data().map_err(|e| anyhow::anyhow!("{e}"))?.to_vec();
    Ok((w, h, stride, bytes))
}

pub struct Stage<'a> {
    plan: &'a Film,
    proxies: Option<&'a Proxies>,
    assets: &'a Assets,
    pub width: i32,
    pub height: i32,
    full: bool,
    decode_threads: i32,
    current_span: Cell<Option<u64>>,
    fonts: HashMap<String, FontFace>,
    images: HashMap<String, ImageSurface>,
    cli_decoders: RefCell<HashMap<CliKey, Vec<CliDecoder>>>,
    layer_sources: RefCell<BTreeMap<usize, layers::LayerSource>>,
    libav_decoders: RefCell<HashMap<LibavKey, Vec<LibavSlot>>>,
    scratch: RefCell<Option<(i32, i32, ImageSurface)>>,
    conv: RefCell<Option<ColorConv>>,
}

pub struct Frame<'a> {
    pub ctx: cairo::Context,
    pub width: f64,
    pub height: f64,
    pub frame: u64,
    pub global_frame: u64,
    pub frames: u64,
    pub total_frames: u64,
    pub seconds: f64,
    pub global_seconds: f64,
    pub clip_seconds: Option<f64>,
    stage: &'a Stage<'a>,
}

impl Frame<'_> {
    pub fn ease(&self, start: f64, duration: f64) -> f64 {
        motion::smoother((self.seconds - start) / duration)
    }
    pub fn global_ease(&self, start: f64, duration: f64) -> f64 {
        motion::smoother((self.global_seconds - start) / duration)
    }
    pub fn font(&self, id: &str) -> Result<&FontFace> {
        self.stage.fonts.get(id).context("Unknown font")
    }
    pub fn image(&self, id: &str) -> Result<&ImageSurface> {
        self.stage.images.get(id).context("Unknown image")
    }
    pub fn video(&self, id: &str, seconds: f64) -> Result<ImageSurface> {
        self.stage.video(id, seconds)
    }
    pub fn draw_fit(&self, image: &ImageSurface, fit: &str, opacity: f64) -> Result<()> {
        let c = &self.ctx;
        let (x, y) = (
            self.width / image.width() as f64,
            self.height / image.height() as f64,
        );
        let (sx, sy) = match fit {
            "contain" => (x.min(y), x.min(y)),
            "cover" => (x.max(y), x.max(y)),
            "fill" => (x, y),
            _ => anyhow::bail!("Invalid fit"),
        };
        c.save()?;
        c.translate(
            (self.width - sx * image.width() as f64) / 2.,
            (self.height - sy * image.height() as f64) / 2.,
        );
        c.scale(sx, sy);
        c.set_source_surface(image, 0., 0.)?;
        let source = c.source();
        source.set_extend(cairo::Extend::Pad);
        if !self.stage.full {
            source.set_filter(Filter::Fast);
        }
        c.rectangle(0., 0., image.width() as f64, image.height() as f64);
        c.clip();
        c.paint_with_alpha(opacity)?;
        c.restore()?;
        Ok(())
    }
}

impl<'a> Stage<'a> {
    #[cfg(test)]
    pub fn new(plan: &'a Film, assets: &'a Assets, full: bool) -> Result<Self> {
        let decoded = DecodedImages::load(plan, assets)?;
        Self::new_with_images(plan, assets, &decoded, full, 0)
    }

    pub fn new_with_images(
        plan: &'a Film,
        assets: &'a Assets,
        decoded: &DecodedImages,
        full: bool,
        decode_threads: i32,
    ) -> Result<Self> {
        let [width, height] = plan
            .size
            .map(|n| if full { n as i32 } else { (n / 4 * 2) as i32 });
        let mut stage = Self {
            plan,
            proxies: None,
            assets,
            width,
            height,
            full,
            decode_threads: if decode_threads == 0 && plan.spans.iter().any(|s| s.video_layers > 0) {
                2
            } else {
                decode_threads
            },
            current_span: Cell::new(None),
            fonts: HashMap::new(),
            images: HashMap::new(),
            cli_decoders: RefCell::default(),
            layer_sources: RefCell::default(),
            libav_decoders: RefCell::default(),
            scratch: RefCell::default(),
            conv: RefCell::default(),
        };
        // Each Stage initializes its own FreeType library so worker threads never share FT_Face.
        let lib = cairo::freetype::Library::init()?;
        for (id, asset) in &plan.assets {
            let path = &assets.files[id];
            match asset.kind.as_str() {
                "font" => {
                    let face = lib
                        .new_face(path, 0)
                        .with_context(|| format!("Cannot load font {id}"))?;
                    stage
                        .fonts
                        .insert(id.clone(), FontFace::create_from_ft(&face)?);
                }
                "image" => {
                    let (w, h, stride, bytes) = decoded
                        .items
                        .get(id)
                        .with_context(|| format!("Image {id}"))?;
                    stage.images.insert(
                        id.clone(),
                        ImageSurface::create_for_data(
                            bytes.clone(),
                            Format::ARgb32,
                            *w,
                            *h,
                            *stride,
                        )?,
                    );
                }
                _ => {}
            }
        }
        Ok(stage)
    }

    pub fn live(&mut self, proxies: &'a Proxies) {
        self.proxies = Some(proxies);
        let scale = (960.0 / self.width.max(self.height) as f64).min(1.);
        self.width = (self.width as f64 * scale).round().max(1.) as i32;
        self.height = (self.height as f64 * scale).round().max(1.) as i32;
    }

    pub fn clear_decoders(&self) {
        self.current_span.set(None);
        self.cli_decoders.borrow_mut().clear();
        self.libav_decoders.borrow_mut().clear();
        self.layer_sources.borrow_mut().clear();
    }

    fn video(&self, id: &str, seconds: f64) -> Result<ImageSurface> {
        // Custom drawing code may inspect a surface's original pixel dimensions.
        self.decode_surface(id, seconds, false)
    }

    fn clip_surface(&self, id: &str, seconds: f64) -> Result<ImageSurface> {
        self.decode_surface(id, seconds, self.proxies.is_some())
    }

    fn resolve_video_source(
        &self,
        id: &str,
        preview: bool,
    ) -> Result<(&Path, [u32; 2], [u32; 2], [u32; 2], bool)> {
        let original = *self.assets.dimensions.get(id).context("Unknown video")?;
        let rate = self.assets.rates[id];
        let video = self
            .proxies
            .filter(|_| preview)
            .and_then(|p| p.videos.get(id));
        let size = video.map_or(original, |v| v.size);
        let file = video.map_or(self.assets.files[id].as_path(), |v| v.path().as_path());
        let is_proxy = file != self.assets.files[id].as_path();
        Ok((file, original, size, rate, is_proxy))
    }

    fn try_libav_decode(
        &self,
        file: &Path,
        rate: [u32; 2],
        target_size: [u32; 2],
        fmt: PixFmt,
        fast_scale: bool,
        index: u64,
        out: &mut [u8],
        stride: i32,
    ) -> bool {
        let key = LibavKey {
            path: file.to_path_buf(),
            width: target_size[0],
            height: target_size[1],
            fmt: fmt as i32,
            fast: fast_scale,
        };
        let mut map = self.libav_decoders.borrow_mut();
        let pool = map.entry(key).or_default();

        // Pick closest forward cursor within 40 frames (or exact match) to avoid seeking.
        let candidate = pool
            .iter()
            .enumerate()
            .filter_map(|(i, slot)| {
                if slot.last_idx == index {
                    Some((0, i))
                } else {
                    index
                        .checked_sub(slot.last_idx)
                        .filter(|gap| *gap <= 40)
                        .map(|gap| (gap + 1, i))
                }
            })
            .min();

        let slot = if let Some((_, i)) = candidate {
            let s = pool.remove(i);
            pool.push(s);
            pool.last_mut().unwrap()
        } else if pool.len() < 2 {
            let Some(decoder) =
                LibavDecoder::open(file, rate, target_size, fmt, fast_scale, self.decode_threads)
            else {
                return false;
            };
            pool.push(LibavSlot {
                decoder,
                last_idx: u64::MAX,
            });
            pool.last_mut().unwrap()
        } else {
            // Reuse least-recently-used slot in-place (seeks inside existing demuxer/codec!).
            let s = pool.remove(0);
            pool.push(s);
            pool.last_mut().unwrap()
        };

        if slot.decoder.read_into(index, out, stride) {
            slot.last_idx = index;
            true
        } else {
            // Drop broken slot and allow fallback
            pool.pop();
            false
        }
    }

    fn decode_surface(&self, id: &str, seconds: f64, preview: bool) -> Result<ImageSurface> {
        ensure!(
            seconds.is_finite() && seconds >= 0.,
            "Invalid video timestamp"
        );
        let (file, original, mut target_size, rate, is_proxy) =
            self.resolve_video_source(id, preview)?;
        // When previewing an unproxied large video, scale down immediately instead of reading 4K BGRA.
        if preview && !is_proxy {
            let cap = self.width.max(self.height).clamp(64, 960) as u32;
            let [ow, oh] = original;
            if ow.max(oh) > cap {
                let half = (cap / 2).max(1) as f64;
                target_size =
                    [ow, oh].map(|v| ((v as f64 * half / ow.max(oh) as f64).round() as u32).max(1) * 2);
            }
        }
        let [w, h] = target_size;
        let [n, d] = rate;
        let index = (seconds * n as f64 / d as f64 + 1e-7).floor() as u64;

        // Fast path: in-process libav decoder (~2ms proxy seek, ~10ms 1080p seek).
        let mut surface = ImageSurface::create(Format::Rgb24, w as i32, h as i32)?;
        let stride = surface.stride();
        {
            let mut data = surface.data().map_err(|e| anyhow::anyhow!("{e}"))?;
            if self.try_libav_decode(
                file,
                rate,
                target_size,
                PixFmt::Bgra,
                preview || !self.full,
                index,
                &mut data,
                stride,
            ) {
                drop(data);
                return Ok(surface);
            }
        }

        // Fallback: software CLI ffmpeg (no `-hwaccel auto`, which slowed M3 raw BGRA 3.7x).
        self.decode_cli(
            id, file, if is_proxy { target_size } else { original },
            target_size, rate, is_proxy, seconds, index, None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn decode_cli(
        &self,
        id: &str,
        file: &Path,
        original: [u32; 2],
        [w, h]: [u32; 2],
        [n, d]: [u32; 2],
        proxy: bool,
        seconds: f64,
        index: u64,
        layer: Option<usize>,
    ) -> Result<ImageSurface> {
        let mut streams = self.cli_decoders.borrow_mut();
        let pool = streams
            .entry((layer, file.to_owned(), [w, h]))
            .or_default();
        let candidate = pool
            .iter()
            .enumerate()
            .filter_map(|(i, dec)| {
                if dec.next.checked_sub(1) == Some(index) && dec.last.is_some() {
                    Some((0, i))
                } else {
                    index
                        .checked_sub(dec.next)
                        .filter(|gap| *gap <= 32)
                        .map(|gap| (gap + 1, i))
                }
            })
            .min();
        if let Some((_, i)) = candidate {
            let stream = pool.remove(i);
            pool.push(stream);
        } else {
            let capacity = if layer.is_some() { 1 } else { 2 };
            if pool.len() == capacity {
                pool.remove(0);
            }
            let seek = if proxy {
                (seconds - 0.1).max(0.)
            } else {
                (seconds.floor() - 1.).max(0.)
            };
            let mut cmd = Command::new("ffmpeg");
            let mut filter =
                format!("fps={n}/{d}:round=near:eof_action=pass,trim=start_pts={index}");
            if original != [w, h] {
                let flags = if self.full {
                    "lanczos+accurate_rnd+full_chroma_int"
                } else {
                    "bilinear"
                };
                filter.push_str(&format!(",scale={w}:{h}:flags={flags}"));
            }
            if layer.is_some() {
                cmd.args(["-threads", "1", "-filter_threads", "1"]);
            }
            let process = crate::ffmpeg::Process::start(
                cmd.args([
                    "-v",
                    "error",
                    "-nostdin",
                    "-copyts",
                    "-start_at_zero",
                    "-ss",
                    &seek.to_string(),
                    "-i",
                ])
                .arg(file)
                .args([
                    "-an",
                    "-fps_mode",
                    "passthrough",
                    "-vf",
                    &filter,
                    "-pix_fmt",
                    "bgra",
                    "-f",
                    "rawvideo",
                    "pipe:1",
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::piped()),
            )?;
            pool.push(CliDecoder {
                process,
                next: index,
                last: None,
            });
        }
        let stream = pool.last_mut().unwrap();
        if stream.next > index {
            return Ok(stream.last.as_ref().unwrap().clone());
        }
        let alpha = layer.is_some() && !self.assets.opaque.contains(id);
        let format = if alpha { Format::ARgb32 } else { Format::Rgb24 };
        let mut surface = ImageSurface::create(format, w as i32, h as i32)?;
        {
            let mut data = surface.data().map_err(|e| anyhow::anyhow!("{e}"))?;
            while stream.next <= index {
                if let Err(error) = stream
                    .process
                    .child
                    .stdout
                    .as_mut()
                    .unwrap()
                    .read_exact(&mut data)
                {
                    stream
                        .process
                        .finish()
                        .with_context(|| format!("Decoding {id} frame {index}"))?;
                    return Err(error).with_context(|| format!("Missing {id} frame {index}"));
                }
                stream.next += 1;
            }
            if alpha {
                layers::premultiply(&mut data);
            }
        }
        stream.last = Some(surface.clone());
        Ok(surface)
    }

    fn take_scratch(&self, w: i32, h: i32) -> Result<ImageSurface> {
        let mut slot = self.scratch.borrow_mut();
        if let Some((sw, sh, surface)) = slot.take()
            && sw == w
            && sh == h
        {
            return Ok(surface);
        }
        Ok(ImageSurface::create(Format::ARgb32, w, h)?)
    }

    fn put_scratch(&self, w: i32, h: i32, surface: ImageSurface) {
        *self.scratch.borrow_mut() = Some((w, h, surface));
    }

    fn convert_bgra_into(&self, w: i32, h: i32, stride: i32, bgra: &[u8], fmt: PixFmt, dst: &mut [u8]) -> bool {
        let mut slot = self.conv.borrow_mut();
        let needs_new = slot
            .as_ref()
            .is_none_or(|c| c.width != w || c.height != h || c.fmt != fmt);
        if needs_new {
            *slot = ColorConv::new(w, h, fmt);
        }
        slot.as_mut()
            .is_some_and(|c| c.convert(bgra, stride, dst))
    }

    fn clip_time(&self, scene: &crate::Scene, frame: u64) -> Option<f64> {
        let [n, d] = self.plan.rate;
        scene.clip.as_ref().map(|c| {
            (c.from as f64 + frame as f64 * c.speed) * d as f64 / n as f64
        })
    }

    fn frame(
        &self,
        ctx: cairo::Context,
        scene: &crate::Scene,
        index: u64,
        size: [u32; 2],
    ) -> Frame<'_> {
        let [n, d] = self.plan.rate;
        let frame = index - scene.start;
        Frame {
            ctx,
            width: size[0] as f64,
            height: size[1] as f64,
            frame,
            global_frame: index,
            frames: scene.frames,
            total_frames: self.plan.frames,
            seconds: frame as f64 * d as f64 / n as f64,
            global_seconds: index as f64 * d as f64 / n as f64,
            clip_seconds: self.clip_time(scene, frame),
            stage: self,
        }
    }

    fn draw_onto(
        &self,
        surface: &mut ImageSurface,
        w: i32,
        h: i32,
        build: &mut Build,
        index: u64,
        base_decoded: bool,
    ) -> Result<()> {
        let span = self.plan.span(index);
        let scene = &self.plan.scenes[span.scene];
        self.retain_layers(span);
        build.location = serde_json::json!({"frame":index,"scene":scene.id});
        if span.video_layers == 0 {
            self.draw_base(surface, w, h, scene, index, base_decoded)?;
            return self.draw_layers(surface, &span.layers, index);
        }
        let cover = self.covering_layer(span);
        let layers = &span.layers[cover.unwrap_or(0)..];
        let base = || {
            if cover.is_some() {
                return Ok(());
            }
            self.draw_base(surface, w, h, scene, index, base_decoded)
        };
        self.decode_with_base(layers, index, base)?;
        self.draw_layers(surface, layers, index)
    }

    fn draw_base(
        &self,
        surface: &mut ImageSurface,
        w: i32,
        h: i32,
        scene: &crate::Scene,
        index: u64,
        base_decoded: bool,
    ) -> Result<()> {
        let clip_seconds = self.clip_time(scene, index - scene.start);

        // Direct-into-scratch fast path: when a visible video clip covers the entire canvas
        // (fill or matching aspect ratio), decode & scale via libav directly into `surface`,
        // eliminating a multi-MB ImageSurface allocation and Cairo software rescaling.
        let mut drew_clip_directly = base_decoded;
        if !base_decoded
            && let Some(c) = &scene.clip
            && c.visible
        {
            let orig = self.assets.dimensions.get(&c.asset).copied();
            let fills_canvas = c.fit == "fill"
                || orig.is_some_and(|[ow, oh]| {
                    (ow as u64) * (h as u64) == (oh as u64) * (w as u64)
                });
            if fills_canvas {
                let seconds = clip_seconds.unwrap();
                let (file, _, _, rate, _) =
                    self.resolve_video_source(&c.asset, self.proxies.is_some())?;
                let src_idx = (seconds * rate[0] as f64 / rate[1] as f64 + 1e-7).floor() as u64;
                let stride = surface.stride();
                let decoded_ok = {
                    let mut data = surface.data().map_err(|e| anyhow::anyhow!("{e}"))?;
                    self.try_libav_decode(
                        file,
                        rate,
                        [w as u32, h as u32],
                        PixFmt::Bgra,
                        !self.full,
                        src_idx,
                        &mut data,
                        stride,
                    )
                };
                if decoded_ok {
                    surface.mark_dirty();
                    drew_clip_directly = true;
                }
            }
        }

        if drew_clip_directly && scene.draw.is_none() {
            return Ok(());
        }
        let ctx = cairo::Context::new(&*surface)?;
        if !drew_clip_directly {
            let opaque_full_clip = scene
                .clip
                .as_ref()
                .is_some_and(|c| c.visible && (c.fit == "fill" || c.fit == "cover"));
            if !opaque_full_clip {
                ctx.set_operator(Operator::Source);
                ctx.set_source_rgb(0., 0., 0.);
                ctx.paint()?;
                ctx.set_operator(Operator::Over);
            }
        }
        if !self.full {
            ctx.set_antialias(Antialias::Fast);
            ctx.set_tolerance(0.5);
        }
        let [width, height] = self.plan.size.map(f64::from);
        ctx.scale(w as f64 / width, h as f64 / height);
        let f = self.frame(ctx, scene, index, self.plan.size);
        if !drew_clip_directly
            && let Some(c) = &scene.clip
            && c.visible
        {
            f.draw_fit(&self.clip_surface(&c.asset, clip_seconds.unwrap())?, &c.fit, 1.)?;
        }
        if let Some(draw) = scene.draw {
            draw(&f)?;
        }
        Ok(f.ctx.status()?)
    }

    pub fn paint(&self, build: &mut Build, index: u64) -> Result<ImageSurface> {
        let mut surface = ImageSurface::create(Format::ARgb32, self.width, self.height)?;
        self.draw_onto(&mut surface, self.width, self.height, build, index, false)?;
        Ok(surface)
    }

    /// Check whether a scene's visible clip covers the entire canvas directly.
    pub fn clip_fills_canvas(&self, scene: &crate::Scene) -> bool {
        let Some(c) = &scene.clip else { return false };
        if !c.visible {
            return false;
        }
        if c.fit == "fill" {
            return true;
        }
        self.assets.dimensions.get(&c.asset).is_some_and(|&[ow, oh]| {
            (ow as u64) * (self.height as u64) == (oh as u64) * (self.width as u64)
        })
    }

    /// Open a sequential in-process libav decoder for a scene's video clip.
    pub fn open_scene_decoder(
        &self,
        scene: &crate::Scene,
        fmt: PixFmt,
        threads: i32,
    ) -> Option<(LibavDecoder, [u32; 2])> {
        let c = scene.clip.as_ref()?;
        let (file, _, _, rate, _) = self.resolve_video_source(&c.asset, false).ok()?;
        let dec = LibavDecoder::open(
            file,
            rate,
            [self.width as u32, self.height as u32],
            fmt,
            !self.full,
            threads,
        )?;
        Some((dec, rate))
    }

    /// Run a scene's `draw` callback directly onto an already-decoded BGRA surface
    /// and convert the result into `out` as NV12 or YUV420p.
    pub fn overlay_and_convert_yuv(
        &self,
        surface: &mut ImageSurface,
        build: &mut Build,
        index: u64,
        fmt: PixFmt,
        out: &mut Vec<u8>,
    ) -> Result<()> {
        let w = self.width;
        let h = self.height;
        let needed = (w as usize) * (h as usize) * 3 / 2;
        out.resize(needed, 0);

        self.draw_onto(surface, w, h, build, index, true)?;
        let stride = surface.stride();
        let ok = {
            let data = surface.data().map_err(|e| anyhow::anyhow!("{e}"))?;
            self.convert_bgra_into(w, h, stride, &data, fmt, out)
        };
        ensure!(ok, "Color conversion failed");
        Ok(())
    }

    /// Render a frame directly to NV12 or YUV420p bytes for MP4 encoding.
    /// Pure-video scenes with matching aspect ratio bypass Cairo completely.
    pub fn render_yuv_into(
        &self,
        build: &mut Build,
        index: u64,
        fmt: PixFmt,
        out: &mut Vec<u8>,
    ) -> Result<()> {
        let w = self.width;
        let h = self.height;
        let needed = (w as usize) * (h as usize) * 3 / 2;
        out.resize(needed, 0);

        let span = self.plan.span(index);
        let scene = &self.plan.scenes[span.scene];
        build.location = serde_json::json!({"frame":index,"scene":scene.id});

        // Fast path: pure video clip with no draw callback and full-canvas coverage.
        if let Some(scene) = self.direct_scene(span)
            && scene.draw.is_none()
            && self.clip_fills_canvas(scene)
        {
            let clip = scene.clip.as_ref().unwrap();
            let seconds = self.clip_time(scene, index - scene.start).unwrap();
            let (file, _, _, rate, _) = self.resolve_video_source(&clip.asset, false)?;
            let src_idx = (seconds * rate[0] as f64 / rate[1] as f64 + 1e-7).floor() as u64;
            if self.try_libav_decode(
                file,
                rate,
                [w as u32, h as u32],
                fmt,
                !self.full,
                src_idx,
                out,
                w,
            ) {
                return Ok(());
            }
        }

        // General Cairo path with reusable scratch surface + NEON libswscale BGRA->YUV.
        let mut surface = self.take_scratch(w, h)?;
        let res = self.draw_onto(&mut surface, w, h, build, index, false);
        if let Err(e) = res {
            self.put_scratch(w, h, surface);
            return Err(e);
        }
        let stride = surface.stride();
        let ok = {
            let data = surface.data().map_err(|e| anyhow::anyhow!("{e}"))?;
            self.convert_bgra_into(w, h, stride, &data, fmt, out)
        };
        self.put_scratch(w, h, surface);
        ensure!(ok, "Color conversion failed");
        Ok(())
    }

    /// Render a live preview packet: 12-byte header `[w, h, fit | (fmt << 8)]` + pixel payload.
    /// Uses NV12 (2.67x smaller than BGRA) when in live mode with even dimensions.
    pub fn compose_live_packet(
        &self,
        build: &mut Build,
        index: u64,
        kind: u8,
    ) -> Result<Vec<u8>> {
        let is_live = self.proxies.is_some();
        let (w, h) = if kind == 1 {
            if is_live && self.width >= 4 && self.height >= 4 {
                (((self.width / 2) & !1).max(2), ((self.height / 2) & !1).max(2))
            } else {
                ((self.width / 2).max(1), (self.height / 2).max(1))
            }
        } else {
            (self.width, self.height)
        };

        let span = self.plan.span(index);
        let scene = &self.plan.scenes[span.scene];
        build.location = serde_json::json!({"frame":index,"scene":scene.id});
        let [n, d] = self.plan.rate;
        let secs = |f: f64| f * d as f64 / n as f64;
        let frame = index - scene.start;
        let clip_seconds = scene
            .clip
            .as_ref()
            .map(|c| secs(c.from as f64 + frame as f64 * c.speed));

        // Direct video cut: skip Cairo and send decoded source pixels straight to GPU.
        if span.layers.is_empty() {
            self.retain_layers(span);
        }
        if kind == 0
            && span.layers.is_empty()
            && scene.draw.is_none()
            && let Some(c) = &scene.clip
            && c.visible
        {
            let fit_mode: u32 = match c.fit.as_str() {
                "contain" => 1,
                "cover" => 2,
                _ => 0,
            };
            let seconds = clip_seconds.unwrap();
            let (file, original, mut target_size, rate, is_proxy) =
                self.resolve_video_source(&c.asset, is_live)?;
            if is_live && !is_proxy {
                let cap = self.width.max(self.height).clamp(64, 960) as u32;
                let [ow, oh] = original;
                if ow.max(oh) > cap {
                    let half = (cap / 2).max(1) as f64;
                    target_size = [ow, oh]
                        .map(|v| ((v as f64 * half / ow.max(oh) as f64).round() as u32).max(1) * 2);
                }
            }
            let [vw, vh] = target_size;
            let src_idx = (seconds * rate[0] as f64 / rate[1] as f64 + 1e-7).floor() as u64;

            if is_live && vw % 2 == 0 && vh % 2 == 0 {
                let payload = (vw as usize) * (vh as usize) * 3 / 2;
                let mut packet = vec![0u8; 12 + payload];
                packet[0..4].copy_from_slice(&(vw as i32).to_le_bytes());
                packet[4..8].copy_from_slice(&(vh as i32).to_le_bytes());
                packet[8..12].copy_from_slice(&(fit_mode | (1u32 << 8)).to_le_bytes());
                if self.try_libav_decode(
                    file,
                    rate,
                    target_size,
                    PixFmt::Nv12,
                    true,
                    src_idx,
                    &mut packet[12..],
                    vw as i32,
                ) {
                    return Ok(packet);
                }
            }
            let image = self.clip_surface(&c.asset, seconds)?;
            let mut packet = Vec::with_capacity((image.stride() * image.height()) as usize + 12);
            packet.extend(image.width().to_le_bytes());
            packet.extend(image.height().to_le_bytes());
            packet.extend(fit_mode.to_le_bytes());
            image
                .with_data(|pixels| packet.extend_from_slice(pixels))
                .map_err(|e| anyhow::anyhow!("{e}"))?;
            return Ok(packet);
        }

        // General Cairo composition with surface reuse.
        let mut surface = self.take_scratch(w, h)?;
        let res = self.draw_onto(&mut surface, w, h, build, index, false);
        if let Err(e) = res {
            self.put_scratch(w, h, surface);
            return Err(e);
        }

        let stride = surface.stride();
        if is_live && w % 2 == 0 && h % 2 == 0 {
            let payload = (w as usize) * (h as usize) * 3 / 2;
            let mut packet = vec![0u8; 12 + payload];
            packet[0..4].copy_from_slice(&w.to_le_bytes());
            packet[4..8].copy_from_slice(&h.to_le_bytes());
            packet[8..12].copy_from_slice(&(1u32 << 8).to_le_bytes());
            let ok = {
                let data = surface.data().map_err(|e| anyhow::anyhow!("{e}"))?;
                self.convert_bgra_into(w, h, stride, &data, PixFmt::Nv12, &mut packet[12..])
            };
            self.put_scratch(w, h, surface);
            if ok {
                return Ok(packet);
            }
            // Fallback to BGRA if converter failed
            let mut surface = self.take_scratch(w, h)?;
            self.draw_onto(&mut surface, w, h, build, index, false)?;
            let mut packet = Vec::with_capacity((surface.stride() * h) as usize + 12);
            packet.extend(w.to_le_bytes());
            packet.extend(h.to_le_bytes());
            packet.extend(0u32.to_le_bytes());
            {
                let data = surface.data().map_err(|e| anyhow::anyhow!("{e}"))?;
                packet.extend_from_slice(&data);
            }
            self.put_scratch(w, h, surface);
            return Ok(packet);
        }

        let mut packet = Vec::with_capacity((stride * h) as usize + 12);
        packet.extend(w.to_le_bytes());
        packet.extend(h.to_le_bytes());
        packet.extend(0u32.to_le_bytes());
        {
            let data = surface.data().map_err(|e| anyhow::anyhow!("{e}"))?;
            packet.extend_from_slice(&data);
        }
        self.put_scratch(w, h, surface);
        Ok(packet)
    }
}
