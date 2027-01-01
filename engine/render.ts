import { execFileSync, spawn } from 'node:child_process'
import { mkdir, rename, rm, writeFile } from 'node:fs/promises'
import { once } from 'node:events'
import { pipeline } from 'node:stream/promises'
import { join } from 'node:path'
import { randomUUID } from 'node:crypto'
import {
  BuildError,
  buildRoot,
  claimSequence,
  previewsRoot,
  publishPreview,
  type BuildCheck,
} from './build-state.ts'
import type { CompiledFilm } from './compile.ts'
import { audioArgs } from './footage.ts'

export interface RenderOptions {
  final: boolean
  sequence?: number
  previewsDir?: string
  checks?: BuildCheck[]
}

export interface RenderOutcome {
  output: string | null
  published: boolean
  stale: boolean
  reason?: string
  hasAudio: boolean
}

export async function renderWithReport(
  film: CompiledFilm,
  [start, end]: [number, number],
  options: RenderOptions,
): Promise<RenderOutcome> {
  const { plan, paint, files, audioAssets, snapshot } = film
  const { final, previewsDir = previewsRoot(), checks = [] } = options
  const sequence = options.sequence ?? (final ? 0 : await claimSequence('preview'))
  const id = plan.name + '-' + (sequence ? String(sequence).padStart(6, '0') + '-' : '') + randomUUID()
  const directory = final ? join('output/films', plan.name) : previewsDir
  await mkdir(directory, { recursive: true })
  const stage = join(directory, '.' + id + '.mp4')
  const finalOutput = join(directory, plan.name + '-' + snapshot.fingerprint.slice(0, 8) + '-' + randomUUID().slice(0, 8) + '.mp4')

  const audio = audioArgs(plan, files, audioAssets, start, end)
  const tRender = Date.now()
  let currentFrame = start
  try {
    let ffmpegErr = ''
    const encoder = spawn(
      'ffmpeg',
      [
        '-loglevel',
        'error',
        '-f',
        'image2pipe',
        '-framerate',
        plan.rate.join('/'),
        '-vcodec',
        'mjpeg',
        '-i',
        'pipe:0',
        ...audio.args,
        '-c:v',
        'libx264',
        '-pix_fmt',
        'yuv420p',
        '-crf',
        final ? '16' : '21',
        '-movflags',
        '+faststart',
        stage,
      ],
      { stdio: ['pipe', 'ignore', 'pipe'] },
    )
    encoder.stderr.on('data', (chunk) => {
      ffmpegErr += chunk.toString()
    })

    async function* frames() {
      for (let index = start; index < end; index++) {
        currentFrame = index
        yield Buffer.from(await paint(index), 'base64')
      }
    }

    try {
      const [[code]] = await Promise.all([
        once(encoder, 'close'),
        pipeline(frames(), encoder.stdin),
      ])
      if (code !== 0) {
        throw new Error('FFmpeg encoding failed (exit ' + code + ')' + (ffmpegErr ? ': ' + ffmpegErr.trim() : ''))
      }
    } catch (error) {
      const scene = plan.scenes.find((s) => currentFrame >= s.start && currentFrame < s.end)
      const message = error instanceof Error ? error.message : String(error)
      checks.push({
        name: 'render',
        status: 'failed',
        detail: message,
        durationMs: Date.now() - tRender,
      })
      throw new BuildError({
        stage: 'render',
        scene: scene?.id,
        frame: currentFrame,
        message,
      })
    } finally {
      encoder.kill()
    }

    checks.push({
      name: 'render',
      status: 'passed',
      detail: end - start + ' frames' + (audio.hasAudio ? ' + audio' : ' (silent)'),
      durationMs: Date.now() - tRender,
    })

    const tVerify = Date.now()
    try {
      const { streams } = JSON.parse(
        execFileSync(
          'ffprobe',
          [
            '-v',
            'error',
            '-count_frames',
            '-show_entries',
            'stream=codec_type,nb_read_frames,duration',
            '-of',
            'json',
            stage,
          ],
          { encoding: 'utf8' },
        ),
      ) as { streams: { codec_type?: string; nb_read_frames?: string; duration?: string }[] }
      const picture = streams.find((s) => s.codec_type === 'video')
      const sound = streams.find((s) => s.codec_type === 'audio')
      if (!picture || Number(picture.nb_read_frames) !== end - start) {
        throw new Error(
          'Incomplete render: expected ' +
            (end - start) +
            ' decoded video frames, got ' +
            (picture?.nb_read_frames ?? '0'),
        )
      }
      if (audio.hasAudio) {
        const vDur = Number(picture.duration)
        const aDur = Number(sound?.duration)
        if (!sound || !Number.isFinite(aDur) || !Number.isFinite(vDur) || !(Math.abs(aDur - vDur) < 0.06)) {
          throw new Error(
            'Audio and video durations differ (video=' + vDur + 's, audio=' + aDur + 's)',
          )
        }
      }
      checks.push({
        name: 'verify',
        status: 'passed',
        detail: picture.nb_read_frames + ' video frames verified',
        durationMs: Date.now() - tVerify,
      })
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error)
      checks.push({
        name: 'verify',
        status: 'failed',
        detail: message,
        durationMs: Date.now() - tVerify,
      })
      throw new BuildError({ stage: 'verify', message })
    }

    const tPublish = Date.now()
    if (final) {
      await rename(stage, finalOutput)
      checks.push({
        name: 'publish',
        status: 'passed',
        detail: 'Exported to ' + finalOutput,
        durationMs: Date.now() - tPublish,
      })
      return { output: finalOutput, published: true, stale: false, hasAudio: audio.hasAudio }
    }

    const pub = await publishPreview({
      filmName: plan.name,
      sequence,
      snapshot,
      plan,
      range: [start, end],
      stagePath: stage,
      previewsDir,
    })
    if (pub.stale) {
      checks.push({
        name: 'publish',
        status: 'skipped',
        detail: pub.reason,
        durationMs: Date.now() - tPublish,
      })
      return {
        output: null,
        published: false,
        stale: true,
        reason: pub.reason,
        hasAudio: audio.hasAudio,
      }
    }

    checks.push({
      name: 'publish',
      status: 'passed',
      detail: 'Published ' + pub.output,
      durationMs: Date.now() - tPublish,
    })
    return { output: pub.output, published: true, stale: false, hasAudio: audio.hasAudio }
  } finally {
    await rm(stage, { force: true })
  }
}

export async function render(
  film: CompiledFilm,
  range: [number, number],
  final: boolean,
): Promise<string> {
  const outcome = await renderWithReport(film, range, { final })
  if (!outcome.output) {
    throw new BuildError({
      stage: 'publish',
      message: outcome.reason ?? 'Render was skipped because inputs became stale',
    })
  }
  return outcome.output
}

export async function renderStills(
  film: CompiledFilm,
  frameIndices: number[],
  outDir = join(buildRoot(), film.plan.name, 'stills'),
): Promise<string[]> {
  await mkdir(outDir, { recursive: true })
  const written: string[] = []
  for (const index of frameIndices) {
    const png = Buffer.from(await film.paintPng(index), 'base64')
    const file = join(outDir, 'frame-' + String(index).padStart(6, '0') + '.png')
    await writeFile(file, png)
    written.push(file)
  }
  return written
}
