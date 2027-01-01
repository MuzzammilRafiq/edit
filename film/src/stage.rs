//! Native Cairo stage. A new surface per frame prevents state leaking across cuts.
use crate::proxy::Proxies;
use crate::{Film, media::Assets, motion, state::Build};
use anyhow::{Context, Result, ensure};
use cairo::{FontFace, Format, ImageSurface};
use std::{
    cell::RefCell,
    collections::HashMap,
    io::Read,
    path::Path,
    process::{Command, Stdio},
};

struct Decoder {
    process: crate::ffmpeg::Process,
    next: u64,
    last: Option<ImageSurface>,
}
pub struct Stage<'a> {
    plan: &'a Film,
    proxies: Option<&'a Proxies>,
    assets: &'a Assets,
    pub width: i32,
    pub height: i32,
    fonts: HashMap<String, FontFace>,
    images: HashMap<String, ImageSurface>,
    decoders: RefCell<HashMap<String, Vec<Decoder>>>,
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
        c.source().set_extend(cairo::Extend::Pad);
        c.rectangle(0., 0., image.width() as f64, image.height() as f64);
        c.clip();
        c.paint_with_alpha(opacity)?;
        c.restore()?;
        Ok(())
    }
}

fn image(path: &Path) -> Result<ImageSurface> {
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("svg"))
    {
        let tree = resvg::usvg::Tree::from_data(&std::fs::read(path)?, &Default::default())?;
        let size = tree.size().to_int_size();
        let mut pixels = resvg::tiny_skia::Pixmap::new(size.width(), size.height())
            .context("Invalid SVG dimensions")?;
        resvg::render(&tree, Default::default(), &mut pixels.as_mut());
        let mut bytes = pixels.take();
        for p in bytes.as_chunks_mut::<4>().0 {
            p.swap(0, 2);
        }
        return Ok(ImageSurface::create_for_data(
            bytes,
            Format::ARgb32,
            size.width() as i32,
            size.height() as i32,
            4 * size.width() as i32,
        )?);
    }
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
    Ok(ImageSurface::create_from_png(&mut png.stdout.as_slice())?)
}
impl<'a> Stage<'a> {
    pub fn new(plan: &'a Film, assets: &'a Assets, full: bool) -> Result<Self> {
        let [width, height] = plan
            .size
            .map(|n| if full { n as i32 } else { (n / 4 * 2) as i32 });
        let mut stage = Self {
            plan,
            proxies: None,
            assets,
            width,
            height,
            fonts: HashMap::new(),
            images: HashMap::new(),
            decoders: RefCell::default(),
        };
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
                    stage.images.insert(
                        id.clone(),
                        image(path).with_context(|| format!("Image {id}"))?,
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
        self.decoders.borrow_mut().clear();
    }

    fn video(&self, id: &str, seconds: f64) -> Result<ImageSurface> {
        // Custom drawing code may inspect a surface's original pixel dimensions.
        self.decode(id, seconds, false, false)
    }

    fn clip(&self, id: &str, seconds: f64) -> Result<ImageSurface> {
        if self.proxies.is_none() {
            return self.video(id, seconds);
        }
        self.decode(id, seconds, true, false).or_else(|error| {
            eprintln!("Retrying original software decode: {error:#}");
            self.clear_decoders();
            self.decode(id, seconds, true, true)
        })
    }

    fn decode(
        &self,
        id: &str,
        seconds: f64,
        preview: bool,
        software: bool,
    ) -> Result<ImageSurface> {
        let original = *self.assets.dimensions.get(id).context("Unknown video")?;
        let video = self
            .proxies
            .filter(|_| preview)
            .and_then(|p| p.videos.get(id));
        let [w, h] = video.map_or(original, |v| v.size);
        let file = video
            .filter(|_| !software)
            .map_or(&self.assets.files[id], |v| v.path());
        let proxy = file != &self.assets.files[id];
        ensure!(
            seconds.is_finite() && seconds >= 0.,
            "Invalid video timestamp"
        );
        let [n, d] = self.assets.rates[id];
        let index = (seconds * n as f64 / d as f64 + 1e-7).floor() as u64;
        let mut streams = self.decoders.borrow_mut();
        // Keep two independent cursors for dissolves between points in one take.
        // Most recently used cursor is last. Prefer an exact match, then the
        // closest forward read before opening another decoder.
        let pool = streams
            .entry(if preview {
                format!("live:{id}:{proxy}")
            } else {
                id.to_owned()
            })
            .or_default();
        let candidate = pool
            .iter()
            .enumerate()
            .filter_map(|(i, d)| {
                if d.next.checked_sub(1) == Some(index) && d.last.is_some() {
                    Some((0, i))
                } else {
                    index
                        .checked_sub(d.next)
                        .filter(|gap| *gap <= 32)
                        .map(|gap| (gap + 1, i))
                }
            })
            .min();
        if let Some((_, i)) = candidate {
            let stream = pool.remove(i);
            pool.push(stream);
        } else {
            if pool.len() == 2 {
                pool.remove(0);
            }
            // Preserve the source timestamp grid when seeking into long takes.
            let seek = if proxy {
                (seconds - 0.1).max(0.)
            } else {
                (seconds.floor() - 1.).max(0.)
            };
            let mut cmd = Command::new("ffmpeg");
            if preview && !proxy && !software {
                cmd.args(["-hwaccel", "auto"]);
            }
            let mut filter =
                format!("fps={n}/{d}:round=near:eof_action=pass,trim=start_pts={index}");
            if original != [w, h] && !proxy {
                filter.push_str(&format!(",scale={w}:{h}:flags=fast_bilinear"));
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
            pool.push(Decoder {
                process,
                next: index,
                last: None,
            });
        }
        let stream = pool.last_mut().unwrap();
        if stream.next > index {
            return Ok(stream.last.as_ref().unwrap().clone());
        }
        let mut surface = ImageSurface::create(Format::Rgb24, w as i32, h as i32)?;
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
        }
        stream.last = Some(surface.clone());
        Ok(surface)
    }

    pub fn paint(&self, build: &mut Build, index: u64) -> Result<ImageSurface> {
        Ok(self.compose(build, index, false)?.0)
    }

    /// A simple cut can go straight to the monitor's GPU for fitting and
    /// compositing. Rust draw callbacks always see the complete Cairo scene.
    pub fn compose(
        &self,
        build: &mut Build,
        index: u64,
        direct: bool,
    ) -> Result<(ImageSurface, u32)> {
        let scene = &self.plan.scenes[self.plan.scenes.partition_point(|s| s.end <= index)];
        if index == scene.start {
            self.decoders.borrow_mut().clear();
        }
        build.location = serde_json::json!({"frame":index,"scene":scene.id});
        let [n, d] = self.plan.rate;
        let secs = |f: f64| f * d as f64 / n as f64;
        let frame = index - scene.start;
        let clip_seconds = scene
            .clip
            .as_ref()
            .map(|c| secs(c.from as f64 + frame as f64 * c.speed));
        if direct
            && scene.draw.is_none()
            && let Some(c) = &scene.clip
        {
            let mode = match c.fit.as_str() {
                "contain" => 1,
                "cover" => 2,
                _ => 0,
            };
            return Ok((self.clip(&c.asset, clip_seconds.unwrap())?, mode));
        }
        let surface = ImageSurface::create(Format::ARgb32, self.width, self.height)?;
        let ctx = cairo::Context::new(&surface)?;
        ctx.set_source_rgb(0., 0., 0.);
        ctx.paint()?;
        let [width, height] = self.plan.size.map(f64::from);
        ctx.scale(self.width as f64 / width, self.height as f64 / height);
        let f = Frame {
            ctx,
            width,
            height,
            frame,
            global_frame: index,
            frames: scene.frames,
            total_frames: self.plan.frames,
            seconds: secs(frame as f64),
            global_seconds: secs(index as f64),
            clip_seconds,
            stage: self,
        };
        if let Some(c) = &scene.clip
            && c.visible
        {
            f.draw_fit(&self.clip(&c.asset, clip_seconds.unwrap())?, &c.fit, 1.)?;
        }
        if let Some(draw) = scene.draw {
            draw(&f)?;
        }
        f.ctx.status()?;
        Ok((surface, 0))
    }
}
