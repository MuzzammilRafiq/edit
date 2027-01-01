import { execFileSync } from 'node:child_process'
import { copyFile, constants, mkdir, rm, stat, writeFile } from 'node:fs/promises'
import { extname, join, resolve } from 'node:path'
import type { Asset, Plan } from './project.ts'

export interface AudioStreamInfo {
  codec: string
  sampleRate: number | null
  channels: number | null
  duration: number | null
}

export interface MediaProbe {
  file: string
  kind: 'video' | 'audio' | 'image' | 'unknown'
  size: [number, number] | null
  rate: [number, number] | null
  duration: number | null
  frames: number | null
  videoCodec: string | null
  pixelFormat: string | null
  rotation: number
  audio: AudioStreamInfo | null
  browserPlayable: boolean
  warnings: string[]
}

const videoExts = new Set(['.mp4', '.m4v', '.webm', '.mov'])
const audioExts = new Set(['.mp3', '.wav', '.m4a', '.aac', '.ogg', '.flac', '.opus'])
const imageExts = new Set(['.png', '.jpg', '.jpeg', '.webp', '.svg', '.gif'])
const fontExts = new Set(['.woff2', '.woff', '.ttf', '.otf'])
const browserVideoCodecs = new Set(['h264', 'vp8', 'vp9', 'av1', 'hevc'])

function gcd(a: number, b: number): number {
  let x = Math.abs(Math.trunc(a))
  let y = Math.abs(Math.trunc(b))
  while (y !== 0) {
    const t = x % y
    x = y
    y = t
  }
  return x || 1
}

function parseRate(raw?: string): [number, number] | null {
  if (!raw || !raw.includes('/')) return null
  const [n, d] = raw.split('/').map(Number)
  if (!Number.isInteger(n) || !Number.isInteger(d) || n <= 0 || d <= 0) return null
  const g = gcd(n, d)
  const rn = n / g
  const rd = d / g
  if (rn > 0xffffffff || rd > 0xffffffff || rn > rd * 1e9) return null
  return [rn, rd]
}

function finiteNumber(value: unknown): number | null {
  const n = Number(value)
  return Number.isFinite(n) && n > 0 ? n : null
}

interface FfprobeStream {
  codec_type?: string
  codec_name?: string
  pix_fmt?: string
  width?: number
  height?: number
  avg_frame_rate?: string
  r_frame_rate?: string
  duration?: string
  sample_rate?: string
  channels?: number
  tags?: { rotate?: string }
  side_data_list?: { rotation?: number }[]
  disposition?: { attached_pic?: number }
}

export function probe(file: string): MediaProbe {
  const abs = resolve(file)
  const ext = extname(abs).toLowerCase()
  if (fontExts.has(ext)) {
    return {
      file: abs,
      kind: 'unknown',
      size: null,
      rate: null,
      duration: null,
      frames: null,
      videoCodec: null,
      pixelFormat: null,
      rotation: 0,
      audio: null,
      browserPlayable: true,
      warnings: [],
    }
  }

  let info: { streams?: FfprobeStream[]; format?: { duration?: string } }
  try {
    info = JSON.parse(
      execFileSync(
        'ffprobe',
        [
          '-v',
          'error',
          '-show_entries',
          'stream=codec_type,codec_name,pix_fmt,width,height,avg_frame_rate,r_frame_rate,duration,sample_rate,channels:stream_tags=rotate:stream_side_data=rotation:stream_disposition=attached_pic:format=duration',
          '-of',
          'json',
          abs,
        ],
        { encoding: 'utf8' },
      ),
    )
  } catch (cause) {
    throw new Error('ffprobe failed for ' + file + ': ' + String(cause))
  }

  const streams = info.streams ?? []
  const video = streams.find((s) => s.codec_type === 'video' && !s.disposition?.attached_pic)
  const audioStream = streams.find((s) => s.codec_type === 'audio')
  const formatDuration = finiteNumber(info.format?.duration)
  const audioInfo: AudioStreamInfo | null = audioStream
    ? {
        codec: audioStream.codec_name ?? 'unknown',
        sampleRate: finiteNumber(audioStream.sample_rate),
        channels: typeof audioStream.channels === 'number' ? audioStream.channels : null,
        duration: finiteNumber(audioStream.duration) ?? formatDuration,
      }
    : null

  if (imageExts.has(ext) && (!video || !formatDuration)) {
    return {
      file: abs,
      kind: 'image',
      size: video?.width && video?.height ? [video.width, video.height] : null,
      rate: null,
      duration: null,
      frames: null,
      videoCodec: video?.codec_name ?? null,
      pixelFormat: video?.pix_fmt ?? null,
      rotation: 0,
      audio: null,
      browserPlayable: true,
      warnings: [],
    }
  }

  if (video) {
    const sideRot = video.side_data_list?.find((d) => typeof d.rotation === 'number')?.rotation
    const tagRot = video.tags?.rotate ? Number(video.tags.rotate) : 0
    const rotation = sideRot ?? (Number.isFinite(tagRot) ? tagRot : 0)
    const rotated = Math.abs(rotation) % 180 === 90
    const size: [number, number] | null =
      video.width && video.height
        ? rotated
          ? [video.height, video.width]
          : [video.width, video.height]
        : null
    const avgRate = parseRate(video.avg_frame_rate)
    const nominalRate = parseRate(video.r_frame_rate)
    const rate = avgRate ?? nominalRate
    const duration = finiteNumber(video.duration) ?? formatDuration
    const frames =
      duration !== null && rate !== null
        ? Math.max(1, Math.floor((duration * rate[0]) / rate[1] + 1e-6))
        : null

    const warnings: string[] = []
    if (!videoExts.has(ext))
      warnings.push('Container ' + ext + ' may not play in Chrome; consider remuxing/transcoding to MP4 (H.264/AAC).')
    if (video.codec_name && !browserVideoCodecs.has(video.codec_name))
      warnings.push('Video codec ' + video.codec_name + ' is not browser-playable; transcode to H.264 yuv420p.')
    if (avgRate && nominalRate) {
      const avgFps = avgRate[0] / avgRate[1]
      const nomFps = nominalRate[0] / nominalRate[1]
      if (Math.abs(avgFps - nomFps) / Math.max(avgFps, nomFps) > 0.02)
        warnings.push('Variable frame rate detected (avg ' + avgFps.toFixed(2) + ' vs nominal ' + nomFps.toFixed(2) + ' fps); seeking may be less exact.')
    }
    const browserPlayable =
      videoExts.has(ext) && (!video.codec_name || browserVideoCodecs.has(video.codec_name))

    return {
      file: abs,
      kind: 'video',
      size,
      rate,
      duration,
      frames,
      videoCodec: video.codec_name ?? null,
      pixelFormat: video.pix_fmt ?? null,
      rotation,
      audio: audioInfo,
      browserPlayable,
      warnings,
    }
  }

  if (audioInfo) {
    return {
      file: abs,
      kind: 'audio',
      size: null,
      rate: null,
      duration: audioInfo.duration,
      frames: null,
      videoCodec: null,
      pixelFormat: null,
      rotation: 0,
      audio: audioInfo,
      browserPlayable: audioExts.has(ext),
      warnings: [],
    }
  }

  return {
    file: abs,
    kind: 'unknown',
    size: null,
    rate: null,
    duration: formatDuration,
    frames: null,
    videoCodec: null,
    pixelFormat: null,
    rotation: 0,
    audio: null,
    browserPlayable: false,
    warnings: ['Could not identify video, audio, or image stream.'],
  }
}

// Copy inputs once into assets/ while keeping original files untouched.
// The resulting film stays ordinary editable TypeScript.
export async function fromFootage(name: string, sources: string[]) {
  const assets: Record<string, Asset> = {}
  const copies: { src: string; rel: string }[] = []
  const scenes: { id: string; frames: number; clip: { asset: string; from: number } }[] = []
  let rate: [number, number] | null = null
  let size: [number, number] | null = null
  let videoCount = 0
  let audioCount = 0
  let imageCount = 0
  let fontCount = 0

  for (const source of sources) {
    const abs = resolve(source)
    const meta = await stat(abs).catch(() => null)
    if (!meta?.isFile() || meta.size === 0)
      throw new Error('Expected a nonempty local file: ' + source)
    const ext = extname(abs).toLowerCase()

    if (fontExts.has(ext)) {
      const id = 'font' + ++fontCount
      const rel = join('fonts', id + ext)
      assets[id] = { kind: 'font', file: rel }
      copies.push({ src: abs, rel })
      continue
    }

    const info = probe(abs)
    if (info.kind === 'video') {
      if (!videoExts.has(ext))
        throw new Error(
          'Expected a local browser-playable video (.mp4, .m4v, .webm, .mov): ' + source,
        )
      if (!info.size || !info.duration || info.duration <= 0)
        throw new Error('Missing picture dimensions or duration: ' + source)
      if (!size) {
        size = [
          Math.max(4, 2 * Math.round(info.size[0] / 2)),
          Math.max(4, 2 * Math.round(info.size[1] / 2)),
        ]
        rate = info.rate ?? [30, 1]
      }
      const id = 'take' + ++videoCount
      const rel = join('footage', id + ext)
      assets[id] = { kind: 'video', file: rel }
      copies.push({ src: abs, rel })
      const frames = Math.max(1, Math.floor((info.duration * rate![0]) / rate![1] + 1e-6))
      scenes.push({ id, frames, clip: { asset: id, from: 0 } })
    } else if (info.kind === 'audio') {
      const id = 'audio' + ++audioCount
      const rel = join('audio', id + ext)
      assets[id] = { kind: 'audio', file: rel }
      copies.push({ src: abs, rel })
    } else if (info.kind === 'image') {
      const id = 'image' + ++imageCount
      const rel = join('images', id + ext)
      assets[id] = { kind: 'image', file: rel }
      copies.push({ src: abs, rel })
    } else {
      throw new Error('Unsupported source file: ' + source)
    }
  }

  if (!scenes.length)
    throw new Error('At least one local video file is required to create a film from footage')

  const root = join('films', name)
  await mkdir('films', { recursive: true })
  await mkdir(root)
  try {
    for (const folder of [
      'assets/footage',
      'assets/audio',
      'assets/images',
      'assets/fonts',
      'scenes',
      'shared',
    ])
      await mkdir(join(root, folder), { recursive: true })
    for (const { src, rel } of copies)
      await copyFile(src, join(root, 'assets', rel), constants.COPYFILE_FICLONE)
    const data = JSON.stringify({ size, rate, assets, scenes }, null, 2)
    await writeFile(
      join(root, 'film.ts'),
      "import type { Film } from '../../engine/project.ts'\n\nexport default " +
        data +
        ' satisfies Film\n',
    )
  } catch (error) {
    await rm(root, { recursive: true, force: true })
    throw error
  }
  return join(root, 'film.ts')
}

function atempoFilters(speed: number): string[] {
  const filters: string[] = []
  let remaining = speed
  while (remaining < 0.5) {
    filters.push('atempo=0.5')
    remaining /= 0.5
  }
  while (remaining > 100) {
    filters.push('atempo=100')
    remaining /= 100
  }
  if (Math.abs(remaining - 1) > 1e-6) filters.push('atempo=' + remaining.toFixed(6))
  return filters
}

function fadeFilters(
  fadeIn: number,
  fadeOut: number,
  fullSeconds: number,
  sliceOffsetSeconds: number,
): string[] {
  if ((fadeIn <= 0 && fadeOut <= 0) || fullSeconds <= 0) return []
  const parts = ['asetpts=PTS-STARTPTS+' + sliceOffsetSeconds.toFixed(6) + '/TB']
  if (fadeIn > 0) parts.push('afade=t=in:st=0:d=' + Math.min(fadeIn, fullSeconds).toFixed(6))
  if (fadeOut > 0) {
    const outDur = Math.min(fadeOut, fullSeconds)
    const outStart = Math.max(0, fullSeconds - outDur)
    parts.push('afade=t=out:st=' + outStart.toFixed(6) + ':d=' + outDur.toFixed(6))
  }
  parts.push('asetpts=N/SR/TB')
  return parts
}

export function filmHasAudio(plan: Plan, audioAssets: Set<string>): boolean {
  if (plan.soundtrack && audioAssets.has(plan.soundtrack)) return true
  if (plan.scenes.some((s) => s.clip && !s.clip.muted && audioAssets.has(s.clip.asset))) return true
  if (plan.audio?.some((t) => audioAssets.has(t.asset))) return true
  return false
}

// Build a single continuous 48 kHz stereo mix across scene clips, optional
// soundtrack, and layered audio tracks. Every cut uses absolute film boundaries
// so rounding at fractional frame rates never accumulates across edits.
export function audioArgs(
  plan: Plan,
  files: Map<string, string>,
  audioAssets: Set<string>,
  start: number,
  end: number,
): { args: string[]; hasAudio: boolean } {
  if (!filmHasAudio(plan, audioAssets)) return { args: [], hasAudio: false }
  const [n, d] = plan.rate
  const sample = (frame: number) => (BigInt(frame) * BigInt(d) * 48000n) / BigInt(n)
  const totalSamples = sample(end) - sample(start)
  if (totalSamples <= 0n) throw new Error('Interval shorter than one audio sample')

  const inputs: string[] = []
  const filters: string[] = []
  const buses: string[] = []
  let nextInput = 1 // 0 is the image2pipe video stream
  let labelSeq = 0
  const nextLabel = (prefix: string) => '[' + prefix + labelSeq++ + ']'

  function addInput(id: string): number {
    const path = files.get(id)
    if (!path) throw new Error('Missing audio asset path: ' + id)
    inputs.push('-i', path)
    return nextInput++
  }

  function silenceSegment(length: bigint, prefix: string): string {
    const out = nextLabel(prefix)
    filters.push('anullsrc=r=48000:cl=stereo,atrim=end_sample=' + length + ',asetpts=N/SR/TB' + out)
    return out
  }

  // 1. Scene clip audio bus (synchronized with picture cuts, speed, volume and fades).
  const hasClipAudio = plan.scenes.some(
    (s) => s.clip && !s.clip.muted && audioAssets.has(s.clip.asset),
  )
  if (hasClipAudio) {
    const clipLabels: string[] = []
    for (const { start: at, end: until, clip } of plan.scenes) {
      const a = Math.max(start, at)
      const b = Math.min(end, until)
      if (a >= b) continue
      const outLen = sample(b) - sample(a)
      if (outLen <= 0n) throw new Error('Clip interval shorter than one audio sample')

      if (!clip || clip.muted || !audioAssets.has(clip.asset)) {
        clipLabels.push(silenceSegment(outLen, 'c'))
        continue
      }

      const idx = addInput(clip.asset)
      const out = nextLabel('c')
      const relStart = sample(a) - sample(at)
      const chain: string[] = [
        '[' + idx + ':a:0]aresample=48000',
        'aformat=channel_layouts=stereo',
        'apad',
      ]

      if (Math.abs(clip.speed - 1) <= 1e-6) {
        const offset = sample(clip.from) + relStart
        chain.push('atrim=start_sample=' + offset + ':end_sample=' + (offset + outLen))
        chain.push('asetpts=N/SR/TB')
      } else {
        const srcOffset = sample(clip.from) + BigInt(Math.round(Number(relStart) * clip.speed))
        // Add a small tail margin before atempo so its overlap-add window never runs dry.
        const srcLen = BigInt(Math.max(1, Math.ceil(Number(outLen) * clip.speed))) + 2048n
        chain.push('atrim=start_sample=' + srcOffset + ':end_sample=' + (srcOffset + srcLen))
        chain.push('asetpts=N/SR/TB')
        chain.push(...atempoFilters(clip.speed))
        chain.push('apad')
        chain.push('atrim=end_sample=' + outLen)
        chain.push('asetpts=N/SR/TB')
      }

      if (Math.abs(clip.volume - 1) > 1e-6) chain.push('volume=' + clip.volume.toFixed(6))
      chain.push(
        ...fadeFilters(
          clip.fadeIn,
          clip.fadeOut,
          Number(sample(until) - sample(at)) / 48000,
          Number(relStart) / 48000,
        ),
      )

      filters.push(chain.join(',') + out)
      clipLabels.push(out)
    }

    if (clipLabels.length === 1) {
      buses.push(clipLabels[0])
    } else if (clipLabels.length > 1) {
      const bus = '[bus_clips]'
      filters.push(clipLabels.join('') + 'concat=n=' + clipLabels.length + ':v=0:a=1' + bus)
      buses.push(bus)
    }
  }

  // 2. Legacy / shorthand full-length soundtrack bus.
  if (plan.soundtrack && audioAssets.has(plan.soundtrack)) {
    const idx = addInput(plan.soundtrack)
    const bus = '[bus_soundtrack]'
    const from = sample(start)
    const to = sample(end)
    filters.push(
      '[' +
        idx +
        ':a:0]aresample=48000,aformat=channel_layouts=stereo,apad,atrim=start_sample=' +
        from +
        ':end_sample=' +
        to +
        ',asetpts=N/SR/TB' +
        bus,
    )
    buses.push(bus)
  }

  // 3. Layered audio tracks (background music, voiceover, SFX).
  for (const track of plan.audio ?? []) {
    if (!audioAssets.has(track.asset)) continue
    const trackEnd = track.at + track.frames
    const a = Math.max(start, track.at)
    const b = Math.min(end, trackEnd)
    if (a >= b) continue

    const leadSamples = sample(a) - sample(start)
    const bodySamples = sample(b) - sample(a)
    const tailSamples = sample(end) - sample(b)
    if (bodySamples <= 0n) continue

    const idx = addInput(track.asset)
    const relStart = sample(a) - sample(track.at)
    const srcStart = sample(track.from) + relStart
    const bodyLabel = nextLabel('t')
    const chain: string[] = [
      '[' + idx + ':a:0]aresample=48000',
      'aformat=channel_layouts=stereo',
      'apad',
      'atrim=start_sample=' + srcStart + ':end_sample=' + (srcStart + bodySamples),
      'asetpts=N/SR/TB',
    ]
    if (Math.abs(track.volume - 1) > 1e-6) chain.push('volume=' + track.volume.toFixed(6))
    chain.push(
      ...fadeFilters(
        track.fadeIn,
        track.fadeOut,
        Number(sample(trackEnd) - sample(track.at)) / 48000,
        Number(relStart) / 48000,
      ),
    )
    filters.push(chain.join(',') + bodyLabel)

    const parts: string[] = []
    if (leadSamples > 0n) parts.push(silenceSegment(leadSamples, 'lead'))
    parts.push(bodyLabel)
    if (tailSamples > 0n) parts.push(silenceSegment(tailSamples, 'tail'))

    if (parts.length === 1) {
      buses.push(parts[0])
    } else {
      const bus = nextLabel('bus_audio_')
      filters.push(parts.join('') + 'concat=n=' + parts.length + ':v=0:a=1' + bus)
      buses.push(bus)
    }
  }

  let mixLabel: string
  if (buses.length === 0) {
    // Film has audio tracks outside this excerpt window: keep a silent audio stream for consistency.
    mixLabel = silenceSegment(totalSamples, 'silent_mix')
  } else if (buses.length === 1) {
    mixLabel = buses[0]
  } else {
    mixLabel = '[mix]'
    filters.push(
      buses.join('') +
        'amix=inputs=' +
        buses.length +
        ':duration=first:normalize=0,atrim=end_sample=' +
        totalSamples +
        ',asetpts=N/SR/TB' +
        mixLabel,
    )
  }

  return {
    hasAudio: true,
    args: [
      ...inputs,
      '-filter_complex',
      filters.join(';'),
      '-map',
      '0:v:0',
      '-map',
      mixLabel,
      '-c:a',
      'aac',
      '-b:a',
      '192k',
    ],
  }
}
