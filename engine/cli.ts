import { chromium } from '@playwright/test'
import { mkdir, writeFile } from 'node:fs/promises'
import { execFileSync } from 'node:child_process'
import { join } from 'node:path'
import {
  BuildError,
  buildRoot,
  checkReviewMatch,
  claimSequence,
  toFailureLocation,
  writeBuildReport,
  type BuildCheck,
  type BuildMode,
  type BuildReport,
  type ReviewStatus,
} from './build-state.ts'
import { compile } from './compile.ts'
import { fromFootage, probe } from './footage.ts'
import { identifier, reviewRange, type Plan } from './project.ts'
import { renderStills, renderWithReport } from './render.ts'

async function createBlank(name: string) {
  const root = join('films', name)
  await mkdir('films', { recursive: true })
  await mkdir(root)
  for (const dir of ['assets', 'scenes', 'shared']) await mkdir(join(root, dir))
  await writeFile(
    join(root, 'film.ts'),
    `import type { Film } from '../../engine/project.ts'
import { opening } from './scenes/opening.ts'

export default {
  size: [1920,1080],
  rate: [24,1],
  assets: {},
  scenes: [
    { id:'opening', frames:72, draw:opening },
  ],
} satisfies Film
`,
  )
  await writeFile(
    join(root, 'scenes/opening.ts'),
    `import type { Draw } from '../../../engine/project.ts'

export const opening: Draw = ({ctx,width,height,ease}) => {
  ctx.fillStyle = '#0e1119'
  ctx.fillRect(0,0,width,height)
  ctx.textAlign = 'center'
  ctx.fillStyle = '#fff3e4'
  ctx.font = '96px sans-serif'
  ctx.fillText('${name}',width/2,height/2+45-24*ease(0,1))
}
`,
  )
  console.log(join(root, 'film.ts'))
}

function parseStillsFrames(plan: Plan, flag?: string): number[] {
  if (!flag) {
    const picked = new Set<number>()
    for (const s of plan.scenes) {
      picked.add(s.start)
      if (s.frames > 2) picked.add(s.start + Math.floor(s.frames / 2))
      if (s.frames > 1) picked.add(s.end - 1)
    }
    return [...picked].sort((a, b) => a - b)
  }
  if (flag.startsWith('--at=')) {
    const raw = flag.slice(5).split(',').filter(Boolean)
    if (!raw.length) throw new Error('Expected comma-separated frame numbers in --at=0,24,48')
    const frames = raw.map((token) => {
      if (!/^\d+$/.test(token)) throw new Error('Invalid frame number: ' + token)
      const n = Number(token)
      if (n < 0 || n >= plan.frames)
        throw new Error('Frame ' + n + ' outside movie 0..' + (plan.frames - 1))
      return n
    })
    return [...new Set(frames)].sort((a, b) => a - b)
  }
  const [a, b] = reviewRange(plan, flag)
  const picked = new Set<number>([a, b - 1])
  if (b - a > 2) picked.add(a + Math.floor((b - a) / 2))
  return [...picked].sort((x, y) => x - y)
}

function usage(): never {
  throw new Error(
    [
      'Usage:',
      '  npm run film -- probe FILE [FILE...]',
      '  npm run film -- new NAME [SOURCE...]',
      '  npm run film -- check NAME',
      '  npm run film -- stills NAME [--at=0,24,48 | --scene=ID | --range=START:END] [--out=DIR]',
      '  npm run film -- preview NAME [--scene=ID | --range=START:END]',
      '  npm run film -- export NAME [--scene=ID | --range=START:END] [--require-reviewed]',
    ].join('\n'),
  )
}

function emptyReview(): ReviewStatus {
  return {
    reviewedFingerprint: null,
    reviewedSequence: null,
    reviewedRange: null,
    reviewedFullFilm: false,
    matchesReviewedPreview: false,
  }
}

async function main() {
  const [command, ...rest] = process.argv.slice(2)
  if (!command) usage()

  if (command === 'probe') {
    if (!rest.length) usage()
    const results = rest.map((file) => probe(file))
    console.log(JSON.stringify(results.length === 1 ? results[0] : results, null, 2))
    return
  }

  const [name, ...args] = rest
  if (!name || !identifier.test(name)) usage()

  if (command === 'new') {
    if (args.length === 0) return createBlank(name)
    console.log(await fromFootage(name, args))
    return
  }

  if (!['check', 'preview', 'export', 'stills'].includes(command)) usage()
  const mode = command as BuildMode

  let rangeFlag: string | undefined
  let outFlag: string | undefined
  let requireReviewed = false

  for (const arg of args) {
    if (arg === '--require-reviewed' && mode === 'export') {
      requireReviewed = true
    } else if (arg.startsWith('--out=') && mode === 'stills') {
      outFlag = arg.slice(6)
      if (!outFlag) usage()
    } else if (
      (arg.startsWith('--scene=') || arg.startsWith('--range=')) &&
      (mode === 'preview' || mode === 'export' || mode === 'stills') &&
      !rangeFlag
    ) {
      rangeFlag = arg
    } else if (arg.startsWith('--at=') && mode === 'stills' && !rangeFlag) {
      rangeFlag = arg
    } else {
      usage()
    }
  }

  execFileSync(
    'sh',
    [
      'scripts/cargo.sh',
      'build',
      '--quiet',
      '-p',
      'edit-engine',
      '--target',
      'wasm32-unknown-unknown',
      '--release',
    ],
    { stdio: 'inherit' },
  )

  const sequence = await claimSequence(mode)
  const checks: BuildCheck[] = []
  let plan: Plan | null = null
  let fingerprint: string | null = null
  let range: [number, number] | null = null
  let review: ReviewStatus = emptyReview()

  const final = mode === 'export' || mode === 'stills'
  const browser = await chromium.launch({ channel: 'chrome' })
  try {
    const film = await compile(await browser.newPage(), name, final, checks)
    plan = film.plan
    fingerprint = film.fingerprint

    const buildDir = join(buildRoot(), name)
    await mkdir(buildDir, { recursive: true })
    await writeFile(join(buildDir, 'plan.json'), JSON.stringify(plan, null, 2) + '\n')

    if (mode === 'check') {
      review = await checkReviewMatch(name, fingerprint)
      const report: BuildReport = {
        ok: true,
        status: 'passed',
        film: name,
        mode,
        sequence,
        fingerprint,
        timestamp: new Date().toISOString(),
        range: [0, plan.frames],
        totalFrames: plan.frames,
        published: false,
        output: null,
        review,
        checks,
      }
      await writeBuildReport(report)
      console.log(JSON.stringify(plan))
      return
    }

    if (mode === 'stills') {
      const frames = parseStillsFrames(plan, rangeFlag)
      range = [frames[0], frames[frames.length - 1] + 1]
      const tStills = Date.now()
      const stills = await renderStills(film, frames, outFlag)
      checks.push({
        name: 'render',
        status: 'passed',
        detail: stills.length + ' PNG stills written',
        durationMs: Date.now() - tStills,
      })
      review = await checkReviewMatch(name, fingerprint)
      const report: BuildReport = {
        ok: true,
        status: 'passed',
        film: name,
        mode,
        sequence,
        fingerprint,
        timestamp: new Date().toISOString(),
        range,
        totalFrames: plan.frames,
        published: false,
        output: null,
        stills,
        review,
        checks,
      }
      await writeBuildReport(report)
      console.log(JSON.stringify({ film: name, frames, stills }, null, 2))
      return
    }

    range = reviewRange(plan, rangeFlag)

    if (mode === 'export') {
      review = await checkReviewMatch(name, fingerprint)
      if (!review.matchesReviewedPreview || !review.reviewedFullFilm) {
        const msg = review.warning ?? 'Current film does not match a full reviewed preview.'
        if (requireReviewed) {
          throw new BuildError({ stage: 'verify', message: msg })
        }
        console.error('Warning: ' + msg)
      }
    }

    const outcome = await renderWithReport(film, range, {
      final: mode === 'export',
      sequence,
      checks,
    })

    review = await checkReviewMatch(name, fingerprint)
    const report: BuildReport = {
      ok: !outcome.stale,
      status: outcome.stale ? 'stale' : 'passed',
      film: name,
      mode,
      sequence,
      fingerprint,
      timestamp: new Date().toISOString(),
      range,
      totalFrames: plan.frames,
      published: outcome.published,
      output: outcome.output,
      review,
      checks,
      ...(outcome.stale && outcome.reason
        ? { failure: { stage: 'publish', message: outcome.reason } }
        : {}),
    }
    await writeBuildReport(report)

    console.log(JSON.stringify(plan))
    if (outcome.stale) {
      console.error('Stale preview skipped: ' + (outcome.reason ?? 'superseded'))
    } else if (outcome.output) {
      console.log(outcome.output)
    }
  } catch (error) {
    const failure = toFailureLocation(error, 'cli')
    review = await checkReviewMatch(name, fingerprint).catch(() => emptyReview())
    const report: BuildReport = {
      ok: false,
      status: 'failed',
      film: name,
      mode,
      sequence,
      fingerprint,
      timestamp: new Date().toISOString(),
      range,
      totalFrames: plan?.frames ?? null,
      published: false,
      output: null,
      review,
      checks,
      failure,
    }
    await writeBuildReport(report).catch(() => undefined)
    throw error
  } finally {
    await browser.close()
  }
}

main().catch((e) => {
  console.error(e instanceof Error ? e.message : String(e))
  process.exitCode = 1
})
