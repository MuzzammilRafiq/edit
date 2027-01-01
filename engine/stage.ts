// Installed into a fresh browser page by the compiler. Keep these functions
// self-contained. Film code itself is bundled, so its imports work normally.
import type { Box, Description, Film, Fit, Plan } from './project.ts'

declare global {
  interface Window {
    EditFilm: Film
    paintFrame: (index: number, format?: 'jpeg' | 'png') => Promise<string>
  }
}

export function describe(): Description {
  const film = window.EditFilm
  if (!film || typeof film !== 'object') throw new Error('Film must export a default Film object')
  const { size, rate, scenes, assets, soundtrack, audio } = film
  if (!Array.isArray(scenes)) throw new Error('Film must export a scenes array')
  return {
    size,
    rate,
    assets,
    soundtrack,
    audio,
    scenes: scenes.map(({ id, frames, clip, draw }) => {
      if (draw !== undefined && typeof draw !== 'function')
        throw new Error(id + ': draw must be a function')
      if (!clip && typeof draw !== 'function')
        throw new Error(id + ': scene must provide a clip, a draw function, or both')
      return clip ? { id, frames, clip } : { id, frames }
    }),
  }
}

export async function installStage({ plan, final }: { plan: Plan; final: boolean }) {
  const wasm = await WebAssembly.instantiate(await (await fetch('/clock.wasm')).arrayBuffer())
  const core = wasm.instance.exports as unknown as {
    frame_ns(n: number, d: number, i: bigint): bigint
    ease_window(t: bigint, start: bigint, duration: bigint): number
    bezier(u: number, x1: number, y1: number, x2: number, y2: number): number
  }
  function ns(s: number) {
    const v = Math.round(s * 1e9)
    if (!Number.isSafeInteger(v) || v < 0) throw new Error('Expected a nonnegative animation time')
    return BigInt(v)
  }
  const stamp = (i: number) => BigInt.asUintN(64, core.frame_ns(...plan.rate, BigInt(i)))
  const images = new Map<string, HTMLImageElement>()
  const videos = new Map<string, HTMLVideoElement>()
  const lastSeek = new Map<string, number>()
  const canvas = document.querySelector('canvas')!
  const [width, height] = plan.size
  const pixels = (v: number) => (final ? v : Math.max(2, 2 * Math.round(v / 4)))
  canvas.width = pixels(width)
  canvas.height = pixels(height)
  const ctx = canvas.getContext('2d')!

  function wait(media: HTMLVideoElement, event: string, id: string) {
    const controller = new AbortController()
    let timer: ReturnType<typeof setTimeout>
    const promise = new Promise<void>((resolve, reject) => {
      const opts = { signal: controller.signal }
      const finish = (ok: boolean) => {
        clearTimeout(timer)
        controller.abort()
        if (ok) resolve()
        else reject(new Error(id + ': video failed during ' + event))
      }
      timer = setTimeout(() => finish(false), 15000)
      media.addEventListener(event, () => finish(true), opts)
      media.addEventListener('error', () => finish(false), opts)
    })
    return {
      promise,
      cancel: () => {
        clearTimeout(timer)
        controller.abort()
      },
    }
  }

  for (const [id, asset] of Object.entries(plan.assets ?? {})) {
    const url = '/asset/' + id
    try {
      if (asset.kind === 'font') {
        const font = await new FontFace(id, 'url(' + url + ')').load()
        document.fonts.add(font)
      } else if (asset.kind === 'image') {
        const image = new Image()
        image.src = url
        await image.decode()
        images.set(id, image)
      } else if (asset.kind === 'video') {
        const video = document.createElement('video')
        video.muted = true
        video.preload = 'auto'
        const ready = wait(video, 'loadeddata', id)
        video.src = url
        await ready.promise
        if (!video.videoWidth) throw new Error('No video stream')
        videos.set(id, video)
      }
    } catch (cause) {
      throw new Error('Cannot load ' + id + ' (' + asset.file + '): ' + String(cause))
    }
  }

  function image(id: string) {
    const img = images.get(id)
    if (!img) throw new Error('Undeclared image: ' + id)
    return img
  }

  async function video(id: string, seconds: number) {
    const clip = videos.get(id)
    if (!clip) throw new Error('Undeclared video: ' + id)
    if (!(seconds >= 0 && seconds < clip.duration))
      throw new Error(
        id +
          ': time ' +
          seconds.toFixed(4) +
          's outside video (' +
          clip.duration.toFixed(4) +
          's)',
      )
    if (lastSeek.get(id) !== seconds && Math.abs(clip.currentTime - seconds) > 1e-6) {
      const ready = wait(clip, 'seeked', id)
      clip.currentTime = seconds
      if (clip.seeking) await ready.promise
      else ready.cancel()
    }
    lastSeek.set(id, seconds)
    return clip
  }

  function drawFit(
    source: HTMLImageElement | HTMLVideoElement,
    fit: Fit = 'contain',
    box?: Box,
  ) {
    const sw = 'videoWidth' in source ? source.videoWidth : source.naturalWidth
    const sh = 'videoHeight' in source ? source.videoHeight : source.naturalHeight
    if (!sw || !sh) return
    const x = box?.x ?? 0
    const y = box?.y ?? 0
    const w = box?.width ?? width
    const h = box?.height ?? height
    if (fit === 'fill') {
      ctx.drawImage(source, x, y, w, h)
      return
    }
    const scale = fit === 'cover' ? Math.max(w / sw, h / sh) : Math.min(w / sw, h / sh)
    const dw = sw * scale
    const dh = sh * scale
    const dx = x + (w - dw) / 2
    const dy = y + (h - dh) / 2
    ctx.save()
    ctx.beginPath()
    ctx.rect(x, y, w, h)
    ctx.clip()
    ctx.drawImage(source, dx, dy, dw, dh)
    ctx.restore()
  }

  window.paintFrame = async (index, format = 'jpeg') => {
    const slot = plan.scenes.findIndex((scene) => index < scene.end)
    if (slot < 0) throw new Error('Frame ' + index + ' outside movie 0..' + plan.frames)
    const scene = plan.scenes[slot]
    const frame = index - scene.start
    const t = stamp(frame)
    const global = stamp(index)
    ctx.reset()
    ctx.scale(canvas.width / width, canvas.height / height)
    try {
      let clipSeconds: number | undefined
      if (scene.clip) {
        clipSeconds =
          Math.abs(scene.clip.speed - 1) <= 1e-6
            ? Number(stamp(scene.clip.from + frame)) / 1e9
            : (Number(stamp(scene.clip.from)) + Number(t) * scene.clip.speed) / 1e9
        if (scene.clip.visible) {
          ctx.fillStyle = '#000000'
          ctx.fillRect(0, 0, width, height)
          drawFit(await video(scene.clip.asset, clipSeconds), scene.clip.fit)
        }
      }
      const draw = window.EditFilm.scenes[slot].draw
      if (draw) {
        await draw({
          ctx,
          width,
          height,
          frame,
          frames: scene.frames,
          seconds: Number(t) / 1e9,
          globalFrame: index,
          globalSeconds: Number(global) / 1e9,
          totalFrames: plan.frames,
          clipSeconds,
          ease: (start, duration) => core.ease_window(t, ns(start), ns(duration)),
          globalEase: (start, duration) => core.ease_window(global, ns(start), ns(duration)),
          bezier: core.bezier,
          image,
          video,
          drawFit,
        })
      }
      return format === 'png'
        ? canvas.toDataURL('image/png').split(',')[1]
        : canvas.toDataURL('image/jpeg', 0.97).split(',')[1]
    } catch (cause) {
      throw new Error(
        scene.id + ' at movie frame ' + index + ' (local ' + frame + '): ' + String(cause),
      )
    }
  }
}
