//! Timed overlays. A layer owns one forward decoder and reuses its scaled pixels
//! across base cuts. Two views of the same file can have different playheads.
use super::*;
use crate::{Layer, plan::Span};

pub(super) struct LayerSource {
    file: PathBuf,
    size: [u32; 2],
    decoder: Option<LibavDecoder>,
    picture: Option<ImageSurface>,
    last: Option<u64>,
}

// FFmpeg provides straight BGRA. Cairo composites premultiplied ARGB32.
pub(super) fn premultiply(data: &mut [u8]) {
    for pixel in data.as_chunks_mut::<4>().0 {
        let a = u16::from(pixel[3]);
        if a != 255 {
            for c in &mut pixel[..3] {
                *c = ((u16::from(*c) * a + 127) / 255) as u8;
            }
        }
    }
}

impl LayerSource {
    // Borrow only this decoder and its pixel buffer. Cairo contexts and the
    // rest of the stage stay on the calling thread.
    fn decode(&mut self, index: u64) -> Result<impl FnOnce() + Send + '_> {
        let picture = self.picture.as_mut().context("Missing layer buffer")?;
        let stride = picture.stride();
        let alpha = picture.format() == Format::ARgb32;
        let mut data = picture.data().map_err(|e| anyhow::anyhow!("{e}"))?;
        let last = &mut self.last;
        let decoder = &mut self.decoder;
        Ok(move || {
            *last = None;
            if decoder
                .as_mut()
                .is_some_and(|d| d.read_into(index, &mut data, stride))
            {
                if alpha {
                    premultiply(&mut data);
                }
                *last = Some(index);
            } else {
                *decoder = None;
            }
        })
    }
}

impl Stage<'_> {
    fn layer_sample(&self, i: usize, index: u64) -> (f64, u64) {
        let scene = &self.plan.layers[i].scene;
        let seconds = self.clip_time(scene, index - scene.start).unwrap();
        let [n, d] = self.assets.rates[&scene.clip.as_ref().unwrap().asset];
        (
            seconds,
            (seconds * n as f64 / d as f64 + 1e-7).floor() as u64,
        )
    }

    // Decode continuing inserts alongside the base. The first frame of an
    // insert sets up its decoder in layer_picture, which also handles seeks,
    // repeated frames, new preview sizes and the FFmpeg fallback.
    pub(super) fn decode_with_base(
        &self,
        layers: &[usize],
        index: u64,
        base: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        if layers.is_empty() || self.layer_sources.borrow().is_empty() {
            return base();
        }
        let mut sources = self.layer_sources.borrow_mut();
        std::thread::scope(|scope| {
            // Further inserts decode inline, keeping the thread count bounded.
            let mut remaining = 3;
            for (&i, source) in sources.iter_mut() {
                if source.decoder.is_none() || layers.binary_search(&i).is_err() {
                    continue;
                }
                let (_, frame) = self.layer_sample(i, index);
                if source.last != Some(frame) {
                    scope.spawn(source.decode(frame)?);
                    remaining -= 1;
                    if remaining == 0 {
                        break;
                    }
                }
            }
            base()
        })
    }

    // The first layer to paint when an opaque video covers the whole picture.
    // Never infer coverage from a drawing callback or a potentially transparent source.
    pub(super) fn covering_layer(&self, span: &Span) -> Option<usize> {
        let [w, h] = self.plan.size;
        span.layers.iter().rposition(|&i| {
            let l = &self.plan.layers[i];
            l.opacity == 1.
                && l.scene.draw.is_none()
                && l.rect.is_none_or(|rect| rect == [0, 0, w, h])
                && l.visible_clip().is_some_and(|clip| {
                    let [ow, oh] = self.assets.dimensions[&clip.asset];
                    self.assets.opaque.contains(&clip.asset)
                        && (clip.fit != "contain" || ow as u64 * h as u64 == oh as u64 * w as u64)
                })
        })
    }

    // Only a topmost opaque insert at native resolution can replace the base
    // on the direct YUV path. Keep layer resizes on the higher-quality scaler.
    pub(super) fn direct_scene(&self, span: &Span) -> Option<&crate::Scene> {
        let Some(&i) = span.layers.last() else {
            return Some(&self.plan.scenes[span.scene]);
        };
        let layer = &self.plan.layers[i];
        let clip = layer.visible_clip()?;
        let native = self.assets.dimensions[&clip.asset] == [self.width as u32, self.height as u32];
        (native && self.covering_layer(span) == Some(span.layers.len() - 1)).then_some(&layer.scene)
    }

    pub(crate) fn retain_layers(&self, span: &Span) {
        let previous = self.current_span.replace(Some(span.start));
        if previous == Some(span.start) {
            return;
        }

        // A long cut list must not retain a codec and its reference frames
        // for every past take. Continuing inserts have independent cursors.
        let asset = |s: &Span| {
            self.direct_scene(s)
                .unwrap_or(&self.plan.scenes[s.scene])
                .clip
                .as_ref()
                .map(|c| &c.asset)
        };
        let changed = previous.is_some_and(|at| asset(self.plan.span(at)) != asset(span));
        if changed {
            self.libav_decoders.borrow_mut().clear();
        }
        self.layer_sources
            .borrow_mut()
            .retain(|i, _| span.layers.binary_search(i).is_ok());
        self.cli_decoders
            .borrow_mut()
            .retain(|(i, ..), _| i.map_or(!changed, |i| span.layers.binary_search(&i).is_ok()));
    }

    fn layer_picture(&self, i: usize, film_frame: u64, size: [u32; 2]) -> Result<ImageSurface> {
        let id = &self.plan.layers[i].visible_clip().unwrap().asset;
        let alpha = !self.assets.opaque.contains(id);
        let (file, original, proxy_size, rate, proxy) =
            self.resolve_video_source(id, self.proxies.is_some() && !alpha)?;
        let (seconds, index) = self.layer_sample(i, film_frame);
        let mut sources = self.layer_sources.borrow_mut();
        if sources
            .get(&i)
            .is_none_or(|s| s.size != size || s.file != file)
        {
            // A live proxy may become available, or playback may change resolution.
            self.cli_decoders
                .borrow_mut()
                .retain(|(key, ..), _| *key != Some(i));
            // Share the remaining codec threads across inserts after reserving
            // two for the base. Large thread pools retain more reference frames.
            let cpus = std::thread::available_parallelism().map_or(1, usize::from);
            let cameras = self.plan.span(film_frame).video_layers;
            let threads = (cpus.saturating_sub(2) / cameras).clamp(1, 3) as i32;
            let decoder = LibavDecoder::open(file, rate, size, PixFmt::Bgra, !self.full, threads);
            let format = if alpha { Format::ARgb32 } else { Format::Rgb24 };
            let picture = decoder
                .as_ref()
                .map(|_| ImageSurface::create(format, size[0] as i32, size[1] as i32))
                .transpose()?;
            sources.insert(
                i,
                LayerSource {
                    file: file.to_owned(),
                    size,
                    decoder,
                    picture,
                    last: None,
                },
            );
        }
        let source = sources.get_mut(&i).unwrap();
        if source.decoder.is_some() && source.last != Some(index) {
            source.decode(index)?();
        }
        if let Some(picture) = &source.picture
            && source.last == Some(index)
        {
            return Ok(picture.clone());
        }
        source.picture = None;
        self.decode_cli(
            id,
            file,
            if proxy { proxy_size } else { original },
            size,
            rate,
            proxy,
            seconds,
            index,
            Some(i),
        )
    }

    // Only requested for inspection of a paused live frame. Render each layer in
    // isolation so transparent holes, moving drawings and clip padding pass through.
    pub(crate) fn layer_hits(&self, index: u64) -> Result<Vec<u8>> {
        let span = self.plan.span(index);
        self.retain_layers(span);
        let mut hits = Vec::new();
        for &i in &span.layers[self.covering_layer(span).unwrap_or(0)..] {
            let layer = &self.plan.layers[i];
            let mut image = ImageSurface::create(Format::ARgb32, self.width, self.height)?;
            self.draw_layer(&image, i, layer, index)?;
            let stride = image.stride() as usize;
            let pixels = image.data().map_err(|e| anyhow::anyhow!("{e}"))?;
            let (w, h) = (self.width as usize, self.height as usize);
            let (mut left, mut top, mut right, mut bottom) = (w, h, 0, 0);
            // Run-length encode occupied 4px cells. This keeps text easy to
            // point at without making the gaps between distant shapes clickable.
            let mut runs = Vec::new();
            let mut alpha = 0u64;
            let mut filled = true;
            for y in (0..h).step_by(4) {
                let mut occupied = vec![false; w.div_ceil(4)];
                for row in y..(y + 4).min(h) {
                    for (x, px) in pixels[row * stride..][..w * 4].chunks_exact(4).enumerate() {
                        let a = px[3];
                        if a == 0 {
                            filled = false;
                            continue;
                        }
                        alpha += u64::from(a);
                        occupied[x / 4] = true;
                        left = left.min(x);
                        right = right.max(x + 1);
                        top = top.min(row);
                        bottom = bottom.max(row + 1);
                    }
                }
                let mut begin = None;
                for (x, set) in occupied.into_iter().chain([false]).enumerate() {
                    if set {
                        begin.get_or_insert(x);
                    } else if let Some(start) = begin.take() {
                        runs.push([y, start * 4, x * 4]);
                    }
                }
            }
            if runs.is_empty() {
                continue;
            }
            // A translucent full-frame wash should leave the shot selectable.
            let wash = filled && alpha < (w * h) as u64 * 200;
            if !wash {
                hits.push(serde_json::json!({
                    "id": layer.scene.id, "bounds": [left, top, right - left, bottom - top],
                    "runs": runs,
                }));
            }
        }
        Ok(serde_json::to_vec(&hits)?)
    }

    pub(super) fn draw_layers(
        &self,
        surface: &ImageSurface,
        layers: &[usize],
        index: u64,
    ) -> Result<()> {
        for &i in layers {
            let layer = &self.plan.layers[i];
            self.draw_layer(surface, i, layer, index)
                .with_context(|| format!("Layer {} at frame {index}", layer.scene.id))?;
        }
        Ok(())
    }

    fn draw_layer(
        &self,
        surface: &ImageSurface,
        i: usize,
        layer: &Layer,
        index: u64,
    ) -> Result<()> {
        let [fw, fh] = self.plan.size;
        let [x, y, w, h] = layer.rect.unwrap_or([0, 0, fw, fh]);
        // Snap both edges, so adjacent panels share a pixel boundary even in a
        // reduced preview. Keep the callback's coordinate space in film pixels.
        let device = |n: u32, full: u32, out: i32| (n as f64 * out as f64 / full as f64).round();
        let left = device(x, fw, surface.width());
        let top = device(y, fh, surface.height());
        let width = device(x + w, fw, surface.width()) - left;
        let height = device(y + h, fh, surface.height()) - top;
        if width == 0. || height == 0. {
            return Ok(());
        }

        // A fresh context prevents a scene's transforms, current path, clip,
        // or drawing operator from leaking into a different callback.
        let ctx = cairo::Context::new(surface)?;
        ctx.translate(left, top);
        ctx.rectangle(0., 0., width, height);
        ctx.clip();
        let group = layer.opacity < 1. && layer.scene.draw.is_some();
        if group {
            ctx.push_group();
        }
        if let Some(clip) = layer.visible_clip() {
            let [ow, oh] = self.assets.dimensions[&clip.asset].map(f64::from);
            let (sx, sy) = (width / ow, height / oh);
            let (dw, dh) = match clip.fit.as_str() {
                "fill" => (width, height),
                fit => {
                    let k = if fit == "cover" {
                        sx.max(sy)
                    } else {
                        sx.min(sy)
                    };
                    ((ow * k).round().max(1.), (oh * k).round().max(1.))
                }
            };
            // Cover can extend well beyond the viewport for panoramic footage.
            // Never allocate an upscaled surface larger than the whole canvas.
            let size = if dw > surface.width() as f64 || dh > surface.height() as f64 {
                [dw.min(ow) as u32, dh.min(oh) as u32]
            } else {
                [dw as u32, dh as u32]
            };
            let picture = self.layer_picture(i, index, size)?;
            ctx.save()?;
            ctx.translate(((width - dw) / 2.).floor(), ((height - dh) / 2.).floor());
            ctx.rectangle(0., 0., dw, dh);
            ctx.clip();
            ctx.scale(dw / size[0] as f64, dh / size[1] as f64);
            ctx.set_source_surface(&picture, 0., 0.)?;
            ctx.source().set_extend(cairo::Extend::Pad);
            ctx.paint_with_alpha(if group { 1. } else { layer.opacity })?;
            ctx.restore()?;
        }
        if let Some(draw) = layer.scene.draw {
            ctx.save()?;
            ctx.scale(width / w as f64, height / h as f64);
            draw(&self.frame(ctx.clone(), &layer.scene, index, [w, h]))?;
            ctx.restore()?;
        }
        if group {
            ctx.pop_group_to_source()?;
            ctx.paint_with_alpha(layer.opacity)?;
        }
        ctx.status()?;
        Ok(())
    }
}
