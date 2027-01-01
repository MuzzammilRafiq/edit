import { execFileSync } from 'node:child_process'
import { open, realpath, stat } from 'node:fs/promises'
import { extname, isAbsolute, join, relative, resolve, sep } from 'node:path'
import { build } from 'vite'
import type { Page, Route } from '@playwright/test'
import {
  BuildError,
  computeInputSnapshot,
  parseTscFailure,
  type BuildCheck,
  type InputSnapshot,
} from './build-state.ts'
import { probe } from './footage.ts'
import { identifier, planFilm, type Plan } from './project.ts'
import { describe, installStage } from './stage.ts'

export async function resolveAsset(root: string, file: string) {
  const project = await realpath(root)
  const base = await realpath(join(project, 'assets'))
  if (base !== join(project, 'assets')) throw new Error('Expected a local assets directory')
  if (isAbsolute(file)) throw new Error('Expected a relative path')
  const path = await realpath(resolve(base, file))
  const rel = relative(base, path)
  if (rel === '..' || rel.startsWith('..' + sep) || isAbsolute(rel))
    throw new Error('Asset escapes assets/')
  const meta = await stat(path)
  if (!meta.isFile() || !meta.size) throw new Error('Missing or empty file')
  return path
}

async function assetsFor(root: string, plan: Plan) {
  const files = new Map<string, string>()
  const audioAssets = new Set<string>()
  const videoDurations = new Map<string, number>()

  for (const [id, asset] of Object.entries(plan.assets ?? {})) {
    try {
      const path = await resolveAsset(root, asset.file)
      if (asset.kind === 'video') {
        const info = probe(path)
        if (!info.size || !info.duration || info.duration <= 0)
          throw new Error('Missing video stream or duration')
        videoDurations.set(id, info.duration)
        if (info.audio) audioAssets.add(id)
      } else if (asset.kind === 'audio') {
        const info = probe(path)
        if (!info.audio) throw new Error('No audio stream')
        audioAssets.add(id)
      }
      files.set(id, path)
    } catch (e) {
      throw new BuildError({
        stage: 'assets',
        asset: id,
        file: join('films', plan.name, 'assets', asset.file),
        message: 'Asset ' + id + ' (' + asset.file + '): ' + (e instanceof Error ? e.message : String(e)),
      })
    }
  }

  if (plan.soundtrack && !audioAssets.has(plan.soundtrack)) {
    throw new BuildError({
      stage: 'assets',
      asset: plan.soundtrack,
      message: 'Soundtrack asset "' + plan.soundtrack + '" has no audio stream',
    })
  }

  for (const [idx, track] of (plan.audio ?? []).entries()) {
    if (!audioAssets.has(track.asset)) {
      throw new BuildError({
        stage: 'assets',
        asset: track.asset,
        message: 'audio[' + idx + '] asset "' + track.asset + '" has no audio stream',
      })
    }
  }

  const [n, d] = plan.rate
  for (const scene of plan.scenes) {
    if (!scene.clip) continue
    const duration = videoDurations.get(scene.clip.asset)
    if (duration === undefined) continue
    const startSec = (scene.clip.from * d) / n
    const lastFrameSec = ((scene.clip.from + (scene.frames - 1) * scene.clip.speed) * d) / n
    if (lastFrameSec >= duration) {
      const maxFrames = Math.max(
        0,
        Math.floor(((duration - startSec) * n) / (d * scene.clip.speed)),
      )
      throw new BuildError({
        stage: 'assets',
        scene: scene.id,
        asset: scene.clip.asset,
        message:
          'Scene "' +
          scene.id +
          '": clip "' +
          scene.clip.asset +
          '" samples up to ' +
          lastFrameSec.toFixed(3) +
          's, exceeding video duration ' +
          duration.toFixed(3) +
          's (from=' +
          scene.clip.from +
          ', frames=' +
          scene.frames +
          ', speed=' +
          scene.clip.speed +
          '; max frames from offset is ' +
          maxFrames +
          ').',
      })
    }
  }

  return { files, audioAssets, videoDurations }
}

// Answer Chrome's byte-range requests from the declared file only. No project
// web server, arbitrary filesystem URLs or remote requests are needed.
async function serveAsset(route: Route, path: string) {
  const range = route.request().headers().range
  if (!range) return route.fulfill({ path })
  const handle = await open(path, 'r')
  try {
    const { size } = await handle.stat()
    const match = /^bytes=(\d+)-(\d*)$/.exec(range)
    const start = Number(match?.[1])
    const end = Math.min(Number(match?.[2] || size - 1), size - 1, start + 4 * 1024 * 1024 - 1)
    if (!match || !(start <= end)) return route.fulfill({ status: 416 })
    const body = Buffer.alloc(end - start + 1)
    const { bytesRead } = await handle.read(body, 0, body.length, start)
    if (bytesRead !== body.length) throw new Error('Asset changed while reading')
    await route.fulfill({
      status: 206,
      body,
      contentType: extname(path).toLowerCase() === '.webm' ? 'video/webm' : 'video/mp4',
      headers: {
        'accept-ranges': 'bytes',
        'content-range': 'bytes ' + start + '-' + end + '/' + size,
      },
    })
  } finally {
    await handle.close()
  }
}

async function bundle(root: string, checks: BuildCheck[]) {
  const entry = join(root, 'film.ts')
  const entryStat = await stat(entry).catch(() => null)
  if (!entryStat?.isFile()) {
    const rel = relative(process.cwd(), entry)
    const message = 'Film entry not found: ' + rel + '. Create it with "npm run film -- new <name>".'
    checks.push({ name: 'typecheck', status: 'failed', detail: message })
    throw new BuildError({ stage: 'typecheck', file: rel, message })
  }
  const t0 = Date.now()
  try {
    execFileSync(
      resolve('node_modules/.bin/tsc'),
      [
        '--noEmit',
        '--strict',
        '--skipLibCheck',
        '--target',
        'ES2022',
        '--module',
        'ESNext',
        '--moduleResolution',
        'Bundler',
        '--allowImportingTsExtensions',
        entry,
      ],
      { encoding: 'utf8', stdio: 'pipe' },
    )
    checks.push({ name: 'typecheck', status: 'passed', durationMs: Date.now() - t0 })
  } catch (error) {
    const e = error as { stdout?: string; stderr?: string; message?: string }
    const output = [e.stdout, e.stderr].filter(Boolean).join('\n').trim() || e.message || ''
    const location = parseTscFailure(output)
    checks.push({
      name: 'typecheck',
      status: 'failed',
      detail: location.message,
      durationMs: Date.now() - t0,
    })
    throw new BuildError(location)
  }

  const t1 = Date.now()
  try {
    const result = await build({
      root,
      configFile: false,
      envFile: false,
      publicDir: false,
      logLevel: 'silent',
      build: {
        write: false,
        minify: false,
        target: 'es2022',
        lib: { entry, name: 'EditFilm', formats: ['iife'] },
      },
    })
    const output = Array.isArray(result) ? result[0] : result
    if (!('output' in output)) throw new Error('Missing film bundle')
    const code = output.output.find((o) => o.type === 'chunk' && o.isEntry)
    if (!code || code.type !== 'chunk') throw new Error('Missing film entry point')
    const modules = new Set<string>([entry, ...Object.keys(code.modules ?? {})])
    checks.push({
      name: 'bundle',
      status: 'passed',
      detail: modules.size + ' modules',
      durationMs: Date.now() - t1,
    })
    return { script: code.code, modules: [...modules] }
  } catch (error) {
    const e = error as {
      message?: string
      id?: string
      loc?: { file?: string; line?: number; column?: number }
    }
    const location = {
      stage: 'bundle' as const,
      file: e.loc?.file ?? e.id ?? relative(process.cwd(), entry),
      line: e.loc?.line,
      column: e.loc?.column,
      message: e.message ?? String(error),
    }
    checks.push({
      name: 'bundle',
      status: 'failed',
      detail: location.message,
      durationMs: Date.now() - t1,
    })
    throw new BuildError(location)
  }
}

export interface CompiledFilm {
  plan: Plan
  paint: (index: number) => Promise<string>
  paintPng: (index: number) => Promise<string>
  files: Map<string, string>
  audioAssets: Set<string>
  soundtrack: string | undefined
  snapshot: InputSnapshot
  fingerprint: string
  checks: BuildCheck[]
}

export async function compile(
  page: Page,
  name: string,
  final: boolean,
  checks: BuildCheck[] = [],
): Promise<CompiledFilm> {
  if (!identifier.test(name))
    throw new BuildError({ stage: 'plan', message: 'Expected a valid film folder name: ' + name })
  const root = resolve('films', name)
  const { script, modules } = await bundle(root, checks)
  let files = new Map<string, string>()

  await page.route('**/*', async (route) => {
    const url = new URL(route.request().url())
    if (url.origin !== 'http://edit.test') return route.abort()
    if (url.pathname === '/')
      return route.fulfill({ contentType: 'text/html', body: '<!doctype html><canvas></canvas>' })
    if (url.pathname === '/clock.wasm')
      return route.fulfill({
        path: resolve('target/wasm32-unknown-unknown/release/edit_engine.wasm'),
        contentType: 'application/wasm',
      })
    const file = url.pathname.startsWith('/asset/') && files.get(url.pathname.slice(7))
    if (!file) return route.abort()
    await serveAsset(route, file)
  })

  await page.goto('http://edit.test/')

  const tPlan = Date.now()
  let plan: Plan
  try {
    await page.addScriptTag({ content: script + '\nwindow.EditFilm = EditFilm.default ?? EditFilm;' })
    plan = planFilm(name, await page.evaluate(describe))
    checks.push({
      name: 'plan',
      status: 'passed',
      detail: plan.scenes.length + ' scenes, ' + plan.frames + ' frames',
      durationMs: Date.now() - tPlan,
    })
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error)
    checks.push({
      name: 'plan',
      status: 'failed',
      detail: message,
      durationMs: Date.now() - tPlan,
    })
    throw new BuildError({
      stage: 'plan',
      file: join('films', name, 'film.ts'),
      message,
    })
  }

  const tAssets = Date.now()
  let audioAssets: Set<string>
  let snapshot: InputSnapshot
  try {
    const resolved = await assetsFor(root, plan)
    files = resolved.files
    audioAssets = resolved.audioAssets
    snapshot = await computeInputSnapshot(plan, modules, files)
    await page.evaluate(installStage, { plan, final })
    checks.push({
      name: 'assets',
      status: 'passed',
      detail: files.size + ' assets',
      durationMs: Date.now() - tAssets,
    })
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error)
    checks.push({
      name: 'assets',
      status: 'failed',
      detail: message,
      durationMs: Date.now() - tAssets,
    })
    if (error instanceof BuildError) throw error
    throw new BuildError({ stage: 'assets', message })
  }

  const paint = (index: number) => page.evaluate((i) => window.paintFrame(i, 'jpeg'), index)
  const paintPng = (index: number) => page.evaluate((i) => window.paintFrame(i, 'png'), index)

  const tBounds = Date.now()
  let checkedFrames = 0
  for (const scene of plan.scenes) {
    const indices = scene.frames > 1 ? [scene.start, scene.end - 1] : [scene.start]
    for (const index of indices) {
      try {
        await paint(index)
        checkedFrames++
      } catch (error) {
        const message = error instanceof Error ? error.message : String(error)
        checks.push({
          name: 'boundaries',
          status: 'failed',
          detail: message,
          durationMs: Date.now() - tBounds,
        })
        throw new BuildError({
          stage: 'boundaries',
          scene: scene.id,
          frame: index,
          message,
        })
      }
    }
  }
  checks.push({
    name: 'boundaries',
    status: 'passed',
    detail: checkedFrames + ' boundary frames',
    durationMs: Date.now() - tBounds,
  })

  return {
    plan,
    paint,
    paintPng,
    files,
    audioAssets,
    soundtrack: plan.soundtrack ? files.get(plan.soundtrack) : undefined,
    snapshot,
    fingerprint: snapshot.fingerprint,
    checks,
  }
}
