import { createHash } from 'node:crypto'
import { createReadStream } from 'node:fs'
import { mkdir, readFile, rename, rm, stat, utimes, writeFile } from 'node:fs/promises'
import { basename, join, relative, resolve } from 'node:path'
import type { Plan } from './project.ts'

export type BuildMode = 'check' | 'preview' | 'export' | 'stills'

export type CheckStage =
  | 'typecheck'
  | 'bundle'
  | 'plan'
  | 'assets'
  | 'boundaries'
  | 'render'
  | 'verify'
  | 'publish'

export interface BuildCheck {
  name: CheckStage
  status: 'passed' | 'failed' | 'skipped'
  detail?: string
  durationMs?: number
}

export interface FailureLocation {
  stage: CheckStage | 'cli'
  message: string
  file?: string
  line?: number
  column?: number
  scene?: string
  frame?: number
  asset?: string
}

export interface ReviewStatus {
  reviewedFingerprint: string | null
  reviewedSequence: number | null
  reviewedRange: [number, number] | null
  reviewedFullFilm: boolean
  matchesReviewedPreview: boolean
  warning?: string
}

export interface BuildReport {
  ok: boolean
  status: 'passed' | 'failed' | 'stale'
  film: string
  mode: BuildMode
  sequence: number
  fingerprint: string | null
  timestamp: string
  range: [number, number] | null
  totalFrames: number | null
  published: boolean
  output: string | null
  stills?: string[]
  review: ReviewStatus
  checks: BuildCheck[]
  failure?: FailureLocation
}

export interface InputSnapshot {
  modules: string[]
  assets: Record<string, string>
  fingerprint: string
  fileHashes: Record<string, string>
}

export interface LatestPreviewRecord {
  sequence: number
  fingerprint: string
  range: [number, number]
  totalFrames: number
  fullFilm: boolean
  output: string
  timestamp: string
}

interface SequenceState {
  sequence: number
  latestPreviewSequence: number
  latestPublishedSequence: number
  latestPublishedFile: string | null
}

export class BuildError extends Error {
  readonly location: FailureLocation
  constructor(location: FailureLocation) {
    super(location.message)
    this.name = 'BuildError'
    this.location = location
  }
}

export function buildRoot() {
  return process.env.EDIT_BUILD_DIR || '.edit/build'
}

export function previewsRoot() {
  return process.env.EDIT_PREVIEWS_DIR || '.edit/previews'
}

function lockDir() {
  return join(buildRoot(), '.lock')
}

function sequenceFile() {
  return join(buildRoot(), 'sequence.json')
}

function sleep(ms: number) {
  return new Promise((r) => setTimeout(r, ms))
}

async function atomicWriteJson(file: string, data: unknown) {
  const dir = resolve(file, '..')
  await mkdir(dir, { recursive: true })
  const tmp = join(dir, '.' + basename(file) + '.' + process.pid + '.' + Date.now() + '.tmp')
  await writeFile(tmp, JSON.stringify(data, null, 2) + '\n')
  await rename(tmp, file)
}

async function readJson<T>(file: string): Promise<T | null> {
  try {
    return JSON.parse(await readFile(file, 'utf8')) as T
  } catch {
    return null
  }
}

export async function withBuildLock<T>(fn: () => Promise<T>): Promise<T> {
  await mkdir(buildRoot(), { recursive: true })
  const lock = lockDir()
  const deadline = Date.now() + 30_000
  while (true) {
    try {
      await mkdir(lock)
      break
    } catch (error) {
      const code = (error as NodeJS.ErrnoException).code
      if (code !== 'EEXIST') throw error
      const meta = await stat(lock).catch(() => null)
      if (meta && Date.now() - meta.mtimeMs > 30_000) {
        await rm(lock, { recursive: true, force: true })
        continue
      }
      if (Date.now() > deadline) throw new Error('Timed out waiting for build lock: ' + lock)
      await sleep(20)
    }
  }
  try {
    return await fn()
  } finally {
    await rm(lock, { recursive: true, force: true })
  }
}

async function readSequenceState(): Promise<SequenceState> {
  return (
    (await readJson<SequenceState>(sequenceFile())) ?? {
      sequence: 0,
      latestPreviewSequence: 0,
      latestPublishedSequence: 0,
      latestPublishedFile: null,
    }
  )
}

export async function claimSequence(mode: BuildMode): Promise<number> {
  return withBuildLock(async () => {
    const state = await readSequenceState()
    state.sequence += 1
    if (mode === 'preview') state.latestPreviewSequence = state.sequence
    await atomicWriteJson(sequenceFile(), state)
    return state.sequence
  })
}

export function hashFile(filePath: string): Promise<string> {
  return new Promise((resolveHash, reject) => {
    const hash = createHash('sha256')
    const stream = createReadStream(filePath)
    stream.on('data', (chunk) => hash.update(chunk))
    stream.on('error', reject)
    stream.on('end', () => resolveHash(hash.digest('hex')))
  })
}

export async function computeInputSnapshot(
  plan: Plan,
  modulePaths: Iterable<string>,
  assetFiles: Map<string, string>,
): Promise<InputSnapshot> {
  const uniqueModules = new Set<string>()
  for (const id of modulePaths) {
    if (!id || id.startsWith('\0')) continue
    const clean = id.split('?')[0]
    const abs = resolve(clean)
    const meta = await stat(abs).catch(() => null)
    if (meta?.isFile()) uniqueModules.add(abs)
  }
  const modules = [...uniqueModules].sort()
  const assetEntries = [...assetFiles.entries()].sort(([a], [b]) => a.localeCompare(b))
  const assets: Record<string, string> = {}
  const fileHashes: Record<string, string> = {}

  const allPaths = new Set<string>(modules)
  for (const [id, file] of assetEntries) {
    const abs = resolve(file)
    assets[id] = abs
    allPaths.add(abs)
  }

  await Promise.all(
    [...allPaths].map(async (file) => {
      fileHashes[file] = await hashFile(file)
    }),
  )

  const digest = createHash('sha256')
  digest.update(
    JSON.stringify({
      plan,
      modules: modules.map((file) => [relative(process.cwd(), file), fileHashes[file]]),
      assets: assetEntries.map(([id, file]) => [id, fileHashes[resolve(file)]]),
    }),
  )
  return {
    modules,
    assets,
    fingerprint: digest.digest('hex'),
    fileHashes,
  }
}

export async function verifySnapshotUnchanged(
  snapshot: InputSnapshot,
): Promise<{ unchanged: boolean; changedFiles: string[] }> {
  const changedFiles: string[] = []
  await Promise.all(
    Object.entries(snapshot.fileHashes).map(async ([file, expected]) => {
      try {
        const current = await hashFile(file)
        if (current !== expected) changedFiles.push(relative(process.cwd(), file))
      } catch {
        changedFiles.push(relative(process.cwd(), file))
      }
    }),
  )
  changedFiles.sort()
  return { unchanged: changedFiles.length === 0, changedFiles }
}

export interface PublishResult {
  published: boolean
  stale: boolean
  output: string | null
  reason?: string
}

export async function publishPreview(params: {
  filmName: string
  sequence: number
  snapshot: InputSnapshot
  plan: Plan
  range: [number, number]
  stagePath: string
  previewsDir?: string
}): Promise<PublishResult> {
  const previewsDir = params.previewsDir ?? previewsRoot()
  await mkdir(previewsDir, { recursive: true })
  return withBuildLock(async () => {
    const state = await readSequenceState()
    if (params.sequence < state.latestPreviewSequence) {
      return {
        published: false,
        stale: true,
        output: null,
        reason:
          'Preview #' +
          params.sequence +
          ' superseded by newer preview request #' +
          state.latestPreviewSequence,
      }
    }

    const check = await verifySnapshotUnchanged(params.snapshot)
    if (!check.unchanged) {
      return {
        published: false,
        stale: true,
        output: null,
        reason:
          'Film inputs changed while preview #' +
          params.sequence +
          ' was rendering: ' +
          check.changedFiles.join(', '),
      }
    }

    const filename =
      String(params.sequence).padStart(6, '0') +
      '-' +
      params.filmName +
      '-' +
      params.snapshot.fingerprint.slice(0, 8) +
      '.mp4'
    const output = join(previewsDir, filename)
    const now = new Date()
    await utimes(params.stagePath, now, now)
    await rename(params.stagePath, output)

    state.latestPublishedSequence = params.sequence
    state.latestPublishedFile = filename
    await atomicWriteJson(sequenceFile(), state)

    const latestRecord: LatestPreviewRecord = {
      sequence: params.sequence,
      fingerprint: params.snapshot.fingerprint,
      range: params.range,
      totalFrames: params.plan.frames,
      fullFilm: params.range[0] === 0 && params.range[1] === params.plan.frames,
      output,
      timestamp: now.toISOString(),
    }
    await atomicWriteJson(join(buildRoot(), params.filmName, 'latest-preview.json'), latestRecord)

    return { published: true, stale: false, output }
  })
}

export async function checkReviewMatch(
  filmName: string,
  fingerprint: string | null,
): Promise<ReviewStatus> {
  const latest = await readJson<LatestPreviewRecord>(
    join(buildRoot(), filmName, 'latest-preview.json'),
  )
  if (!latest) {
    return {
      reviewedFingerprint: null,
      reviewedSequence: null,
      reviewedRange: null,
      reviewedFullFilm: false,
      matchesReviewedPreview: false,
      warning: 'No preview has been published for this film yet.',
    }
  }
  if (!fingerprint) {
    return {
      reviewedFingerprint: latest.fingerprint,
      reviewedSequence: latest.sequence,
      reviewedRange: latest.range,
      reviewedFullFilm: latest.fullFilm,
      matchesReviewedPreview: false,
      warning: 'Current build did not produce a valid input fingerprint.',
    }
  }
  if (latest.fingerprint !== fingerprint) {
    return {
      reviewedFingerprint: latest.fingerprint,
      reviewedSequence: latest.sequence,
      reviewedRange: latest.range,
      reviewedFullFilm: latest.fullFilm,
      matchesReviewedPreview: false,
      warning:
        'Film inputs changed since the last published preview (#' +
        latest.sequence +
        '). Publish and review a fresh preview before delivering.',
    }
  }
  if (!latest.fullFilm) {
    return {
      reviewedFingerprint: latest.fingerprint,
      reviewedSequence: latest.sequence,
      reviewedRange: latest.range,
      reviewedFullFilm: false,
      matchesReviewedPreview: true,
      warning:
        'Inputs match preview #' +
        latest.sequence +
        ', but that preview only covered frames ' +
        latest.range[0] +
        '..' +
        latest.range[1] +
        ' of ' +
        latest.totalFrames +
        '.',
    }
  }
  return {
    reviewedFingerprint: latest.fingerprint,
    reviewedSequence: latest.sequence,
    reviewedRange: latest.range,
    reviewedFullFilm: true,
    matchesReviewedPreview: true,
  }
}

export async function writeBuildReport(report: BuildReport): Promise<void> {
  const reportPath = join(buildRoot(), report.film, 'report.json')
  await withBuildLock(async () => {
    const existing = await readJson<BuildReport>(reportPath)
    // Never let a slower stale run overwrite a newer run's report.
    if (existing && existing.sequence > report.sequence) return
    await atomicWriteJson(reportPath, report)
  })
}

export function parseTscFailure(output: string): FailureLocation {
  const text = output.trim()
  const match = /^(.+?)\((\d+),(\d+)\):\s*error\s+(TS\d+):\s*(.+)$/m.exec(text)
  if (match) {
    return {
      stage: 'typecheck',
      file: match[1],
      line: Number(match[2]),
      column: Number(match[3]),
      message: text,
    }
  }
  return {
    stage: 'typecheck',
    message: text || 'TypeScript type check failed',
  }
}

export function toFailureLocation(error: unknown, fallbackStage: CheckStage | 'cli'): FailureLocation {
  if (error instanceof BuildError) return error.location
  const message = error instanceof Error ? error.message : String(error)
  return { stage: fallbackStage, message }
}
