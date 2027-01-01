// The public interface for a film. Sources are relative to its assets/ folder.
export interface Asset {
  kind: 'image' | 'video' | 'font' | 'audio'
  file: string
}

export type Fit = 'contain' | 'cover' | 'fill'

export interface Box {
  x: number
  y: number
  width: number
  height: number
}

export interface Clip {
  /** Declared video asset ID. */
  asset: string
  /** Start frame offset in the source video at the film frame rate (default 0). */
  from?: number
  /** Playback speed multiplier (default 1). Must be positive. */
  speed?: number
  /** Mute this clip's source audio (default false). */
  muted?: boolean
  /** Linear audio gain multiplier (default 1). Must be nonnegative. */
  volume?: number
  /** Audio fade-in duration in seconds (default 0). */
  fadeIn?: number
  /** Audio fade-out duration in seconds (default 0). */
  fadeOut?: number
  /** How the clip fits the canvas when auto-drawn (default 'contain'). */
  fit?: Fit
  /** Set false to keep clip audio synced while drawing picture manually in draw(). Default true. */
  visible?: boolean
}

export interface AudioTrack {
  /** Declared audio or video asset ID. */
  asset: string
  /** Film frame where this audio starts (default 0). */
  at?: number
  /** Start frame offset in the source at the film frame rate (default 0). */
  from?: number
  /** Duration in film frames (default: remaining film frames from `at`). */
  frames?: number
  /** Linear audio gain multiplier (default 1). Must be nonnegative. */
  volume?: number
  /** Fade-in duration in seconds (default 0). */
  fadeIn?: number
  /** Fade-out duration in seconds (default 0). */
  fadeOut?: number
}

export interface Frame {
  ctx: CanvasRenderingContext2D
  width: number
  height: number
  /** Zero-based frame and seconds relative to the start of this scene. */
  frame: number
  seconds: number
  frames: number
  /** Coordinates in the full movie, even during partial renders. */
  globalFrame: number
  globalSeconds: number
  totalFrames: number
  /** Exact source time in seconds when the scene declares a clip. */
  clipSeconds?: number
  ease(startSeconds: number, durationSeconds: number): number
  globalEase(startSeconds: number, durationSeconds: number): number
  bezier(progress: number, x1: number, y1: number, x2: number, y2: number): number
  image(id: string): HTMLImageElement
  video(id: string, sourceSeconds: number): Promise<HTMLVideoElement>
  drawFit(source: HTMLImageElement | HTMLVideoElement, fit?: Fit, box?: Box): void
}

export type Draw = (frame: Frame) => void | Promise<void>

export interface Scene {
  id: string
  frames: number
  clip?: Clip
  draw?: Draw
}

export interface Film {
  size: readonly [number, number]
  rate: readonly [number, number]
  assets?: Record<string, Asset>
  /** One optional pre-mixed soundtrack, aligned with frame zero. */
  soundtrack?: string
  /** Optional layered audio tracks mixed with scene clip audio and/or soundtrack. */
  audio?: readonly AudioTrack[]
  scenes: readonly Scene[]
}

export interface PlannedClip {
  asset: string
  from: number
  speed: number
  muted: boolean
  volume: number
  fadeIn: number
  fadeOut: number
  fit: Fit
  visible: boolean
}

export interface PlannedAudioTrack {
  asset: string
  at: number
  from: number
  frames: number
  volume: number
  fadeIn: number
  fadeOut: number
}

export interface PlannedScene {
  id: string
  frames: number
  start: number
  end: number
  clip?: PlannedClip
}

export type Description = {
  size: readonly [number, number]
  rate: readonly [number, number]
  assets?: Record<string, Asset>
  soundtrack?: string
  audio?: readonly AudioTrack[]
  scenes: readonly { id: string; frames: number; clip?: Clip }[]
}

export interface Plan {
  name: string
  size: readonly [number, number]
  rate: readonly [number, number]
  assets: Record<string, Asset>
  soundtrack?: string
  audio?: PlannedAudioTrack[]
  frames: number
  scenes: PlannedScene[]
}

export const identifier = /^[a-zA-Z0-9][a-zA-Z0-9_-]*$/
const fits = new Set<Fit>(['contain', 'cover', 'fill'])

function nonNegativeNumber(value: unknown, fallback: number, label: string): number {
  if (value === undefined) return fallback
  if (typeof value !== 'number' || !Number.isFinite(value) || value < 0)
    throw new Error(label + ': expected a nonnegative finite number')
  return value
}

function nonNegativeFrame(value: unknown, fallback: number, label: string): number {
  if (value === undefined) return fallback
  if (typeof value !== 'number' || !Number.isSafeInteger(value) || value < 0)
    throw new Error(label + ': expected a nonnegative whole frame number')
  return value
}

export function planFilm(name: string, film: Description): Plan {
  if (!identifier.test(name)) throw new Error('Invalid film name')
  const { size, rate, assets = {}, soundtrack } = film
  if (size?.length !== 2 || !size.every((x) => Number.isSafeInteger(x) && x >= 4 && x % 2 === 0))
    throw new Error('size must contain two positive even dimensions of at least 4 pixels')
  if (
    rate?.length !== 2 ||
    !rate.every((x) => Number.isInteger(x) && x > 0 && x <= 0xffffffff) ||
    rate[0] > rate[1] * 1e9
  )
    throw new Error('rate must be a positive [numerator, denominator] frame rate')
  for (const [id, asset] of Object.entries(assets)) {
    if (
      !identifier.test(id) ||
      !['image', 'video', 'font', 'audio'].includes(asset.kind) ||
      !asset.file
    )
      throw new Error('Invalid asset declaration: ' + id)
  }
  if (soundtrack !== undefined && !['audio', 'video'].includes(assets[soundtrack]?.kind))
    throw new Error('Soundtrack must name a declared audio or video asset: ' + soundtrack)
  if (!film.scenes?.length) throw new Error('The film needs at least one scene')
  const ids = new Set<string>()
  let frames = 0
  const scenes: PlannedScene[] = film.scenes.map(({ id, frames: count, clip }) => {
    if (typeof id !== 'string' || !identifier.test(id) || ids.has(id))
      throw new Error('Invalid or duplicate scene ID: ' + id)
    ids.add(id)
    if (!Number.isSafeInteger(count) || count < 1)
      throw new Error(id + ': expected a positive whole frame count')
    const start = frames
    frames += count
    if (
      !Number.isSafeInteger(frames) ||
      (BigInt(frames) * BigInt(rate[1]) * 1000000000n) / BigInt(rate[0]) > 0xffffffffffffffffn
    )
      throw new Error(id + ': movie exceeds the frame clock')
    let plannedClip: PlannedClip | undefined
    if (clip !== undefined) {
      const videoAssets = Object.entries(assets)
        .filter(([, a]) => a.kind === 'video')
        .map(([k]) => k)
      if (!clip.asset || assets[clip.asset]?.kind !== 'video') {
        const hint = videoAssets.length
          ? ' Available video assets: ' + videoAssets.join(', ')
          : ' No video assets are declared.'
        throw new Error(id + ': clip.asset must name a declared video asset: ' + clip.asset + '.' + hint)
      }
      const from = nonNegativeFrame(clip.from, 0, id + '.clip.from')
      const speed = clip.speed === undefined ? 1 : clip.speed
      if (typeof speed !== 'number' || !Number.isFinite(speed) || speed <= 0)
        throw new Error(id + '.clip.speed: expected a positive finite number')
      const muted = Boolean(clip.muted ?? false)
      const volume = nonNegativeNumber(clip.volume, 1, id + '.clip.volume')
      const fadeIn = nonNegativeNumber(clip.fadeIn, 0, id + '.clip.fadeIn')
      const fadeOut = nonNegativeNumber(clip.fadeOut, 0, id + '.clip.fadeOut')
      const fit = clip.fit ?? 'contain'
      if (!fits.has(fit))
        throw new Error(id + '.clip.fit: expected contain, cover, or fill')
      const visible = clip.visible ?? true
      if (typeof visible !== 'boolean')
        throw new Error(id + '.clip.visible: expected a boolean')
      plannedClip = { asset: clip.asset, from, speed, muted, volume, fadeIn, fadeOut, fit, visible }
    }
    return plannedClip ? { id, frames: count, start, end: frames, clip: plannedClip } : { id, frames: count, start, end: frames }
  })

  let audio: PlannedAudioTrack[] | undefined
  if (film.audio !== undefined) {
    if (!Array.isArray(film.audio)) throw new Error('audio must be an array of audio tracks')
    if (film.audio.length > 0) {
      audio = film.audio.map((track, idx) => {
        const label = 'audio[' + idx + ']'
        if (!track.asset || !['audio', 'video'].includes(assets[track.asset]?.kind))
          throw new Error(label + ': asset must name a declared audio or video asset: ' + track.asset)
        const at = nonNegativeFrame(track.at, 0, label + '.at')
        if (at >= frames)
          throw new Error(label + '.at: ' + at + ' is at or past film end (' + frames + ')')
        const from = nonNegativeFrame(track.from, 0, label + '.from')
        const trackFrames =
          track.frames === undefined ? frames - at : track.frames
        if (!Number.isSafeInteger(trackFrames) || trackFrames < 1)
          throw new Error(label + '.frames: expected a positive whole frame count')
        if (at + trackFrames > frames)
          throw new Error(label + ': ends at frame ' + (at + trackFrames) + ', past film end (' + frames + ')')
        const volume = nonNegativeNumber(track.volume, 1, label + '.volume')
        const fadeIn = nonNegativeNumber(track.fadeIn, 0, label + '.fadeIn')
        const fadeOut = nonNegativeNumber(track.fadeOut, 0, label + '.fadeOut')
        return { asset: track.asset, at, from, frames: trackFrames, volume, fadeIn, fadeOut }
      })
    }
  }

  const plan: Plan = { name, size, rate, assets, frames, scenes }
  if (soundtrack !== undefined) plan.soundtrack = soundtrack
  if (audio) plan.audio = audio
  return plan
}

export function reviewRange(plan: Plan, flag?: string): [number, number] {
  if (flag === undefined) return [0, plan.frames]
  if (flag.startsWith('--scene=')) {
    const scene = plan.scenes.find((s) => s.id === flag.slice(8))
    if (!scene)
      throw new Error('Unknown scene. Available: ' + plan.scenes.map((s) => s.id).join(', '))
    return [scene.start, scene.end]
  }
  if (!/^--range=\d+:\d+$/.test(flag)) throw new Error('Expected --scene=ID or --range=START:END')
  const [a, b] = flag.slice(8).split(':').map(Number)
  if (a >= b || b > plan.frames)
    throw new Error('Expected a nonempty range within 0..' + plan.frames)
  return [a, b]
}
