import test from 'node:test'
import assert from 'node:assert/strict'
import { execFileSync, spawn } from 'node:child_process'
import {
  existsSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  statSync,
  symlinkSync,
  writeFileSync,
} from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { randomUUID } from 'node:crypto'
import { chromium } from '@playwright/test'
import type { BuildReport } from '../engine/build-state.ts'
import { compile, resolveAsset } from '../engine/compile.ts'
import { planFilm, reviewRange, type Description } from '../engine/project.ts'
import { render } from '../engine/render.ts'

const description: Description = {
  size: [640, 360],
  rate: [24, 1],
  scenes: [
    { id: 'intro', frames: 12 },
    { id: 'interview', frames: 48 },
  ],
}

function decodeMonoPcm(file: string): Int16Array {
  const pcm = execFileSync('ffmpeg', [
    '-v',
    'error',
    '-i',
    file,
    '-map',
    '0:a',
    '-ac',
    '1',
    '-ar',
    '48000',
    '-f',
    's16le',
    '-',
  ])
  return new Int16Array(pcm.buffer, pcm.byteOffset, pcm.length / 2)
}

function firstPulseSample(samples: Int16Array, fromSample = 0, threshold = 1000): number {
  for (let i = fromSample; i < samples.length; i++) {
    if (Math.abs(samples[i]) > threshold) return i
  }
  return -1
}

function isolatedEnv(root: string) {
  return {
    ...process.env,
    EDIT_BUILD_DIR: join(root, 'build'),
    EDIT_PREVIEWS_DIR: join(root, 'previews'),
  }
}

test('durations set downstream starts, and excerpts keep movie time', () => {
  const plan = planFilm('short', description)
  assert.equal(plan.frames, 60)
  assert.deepEqual(reviewRange(plan, '--scene=interview'), [12, 60])
  assert.deepEqual(reviewRange(plan, '--range=10:15'), [10, 15])
  const longer = planFilm('short', {
    ...description,
    scenes: [{ id: 'intro', frames: 18 }, description.scenes[1]],
  })
  assert.deepEqual(reviewRange(longer, '--scene=interview'), [18, 66])
})

test('bad scene, clip, audio declarations, formats and render bounds fail early', () => {
  const plan = planFilm('short', description)
  for (const flag of [
    '--scene=missing',
    '--range=10:10',
    '--range=10:61',
    '--range=-1:7',
    '--unknown',
  ]) {
    assert.throws(() => reviewRange(plan, flag))
  }
  const badPatches: Partial<Description>[] = [
    { size: [641, 360] },
    { rate: [24, 0] },
    { scenes: [] },
    { scenes: [{ id: 'bad', frames: 0.5 }] },
    { scenes: [...description.scenes, description.scenes[0]] },
    { soundtrack: 'missing' },
    {
      assets: { v: { kind: 'video', file: 'v.mp4' } },
      scenes: [{ id: 'a', frames: 12, clip: { asset: 'missing' } }],
    },
    {
      assets: { v: { kind: 'video', file: 'v.mp4' } },
      scenes: [{ id: 'a', frames: 12, clip: { asset: 'v', from: -1 } }],
    },
    {
      assets: { v: { kind: 'video', file: 'v.mp4' } },
      scenes: [{ id: 'a', frames: 12, clip: { asset: 'v', speed: 0 } }],
    },
    {
      assets: { bgm: { kind: 'audio', file: 'bgm.wav' } },
      audio: [{ asset: 'bgm', at: 60 }],
    },
    {
      assets: { bgm: { kind: 'audio', file: 'bgm.wav' } },
      audio: [{ asset: 'bgm', at: 40, frames: 25 }],
    },
  ]
  for (const patch of badPatches)
    assert.throws(() => planFilm('short', { ...description, ...patch }))
})

test('a fresh film loads footage, a graphic and sync audio, and renders a scene in isolation', async (t) => {
  const name = 'test-' + randomUUID()
  const root = join('films', name)
  const assets = join(root, 'assets')
  const envDir = mkdtempSync(join(tmpdir(), 'edit-test-'))
  t.after(() => rmSync(envDir, { recursive: true, force: true }))
  const env = isolatedEnv(envDir)
  const run = (...args: string[]) =>
    execFileSync(process.execPath, ['engine/cli.ts', ...args], { stdio: 'pipe', env })

  run('new', name)
  t.after(() => rmSync(root, { recursive: true, force: true }))
  assert.throws(() => run('new', name))
  assert.match(readFileSync(join(root, 'film.ts'), 'utf8'), /opening/)
  assert.match(run('check', name).toString(), /"frames":72/)
  await assert.rejects(resolveAsset(root, 'missing.png'))
  await assert.rejects(resolveAsset(root, '../film.ts'))
  symlinkSync('../film.ts', join(assets, 'escape.ts'))
  await assert.rejects(resolveAsset(root, 'escape.ts'))
  writeFileSync(
    join(assets, 'badge.svg'),
    '<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect width="16" height="16" fill="red"/></svg>',
  )
  execFileSync('ffmpeg', [
    '-v',
    'error',
    '-f',
    'lavfi',
    '-i',
    'testsrc2=size=160x90:rate=24:duration=2',
    '-f',
    'lavfi',
    '-i',
    "aevalsrc='if(between(t,1.2,1.3),0.25,0)':s=48000:d=2",
    '-c:a',
    'aac',
    '-c:v',
    'libx264',
    join(assets, 'clip.mp4'),
  ])
  writeFileSync(
    join(root, 'film.ts'),
    `
import type { Film, Draw } from '../../engine/project.ts'
const draw: Draw = async f => {
  if (f.frame !== f.globalFrame%24) throw new Error('wrong local time')
  f.ctx.drawImage(await f.video('source',f.globalSeconds),0,0)
  f.ctx.drawImage(f.image('badge'),0,0)
}
export default {
  size:[160,90], rate:[24,1],
  assets:{source:{kind:'video',file:'clip.mp4'},badge:{kind:'image',file:'badge.svg'}},
  soundtrack:'source',
  scenes:[{id:'first',frames:24,draw},{id:'last',frames:24,draw}]
} satisfies Film
`,
  )
  const browser = await chromium.launch({ channel: 'chrome' })
  t.after(() => browser.close())
  const film = await compile(await browser.newPage(), name, true)
  assert.equal(await film.paint(25), await film.paint(25))
  const out = await render(film, reviewRange(film.plan, '--scene=last'), true)
  t.after(() => rmSync(join('output/films', name), { recursive: true, force: true }))
  const first = firstPulseSample(decodeMonoPcm(out))
  assert.ok(Math.abs(first - 9600) < 120, 'audio must start 0.2s into the second scene, got ' + first)
  rmSync(join(assets, 'badge.svg'))
  await assert.rejects(compile(await browser.newPage(), name, true), /Asset badge/)
})

test('footage import, cuts, reordering, audio sync, layered audio, overlays and stills work end-to-end', async (t) => {
  const name = 'test-' + randomUUID()
  const root = join('films', name)
  const mediaDir = mkdtempSync(join(tmpdir(), 'edit-media-'))
  const envDir = mkdtempSync(join(tmpdir(), 'edit-env-'))
  t.after(() => {
    rmSync(root, { recursive: true, force: true })
    rmSync(join('output/films', name), { recursive: true, force: true })
    rmSync(mediaDir, { recursive: true, force: true })
    rmSync(envDir, { recursive: true, force: true })
  })
  const env = isolatedEnv(envDir)
  const run = (...args: string[]) =>
    execFileSync(process.execPath, ['engine/cli.ts', ...args], {
      encoding: 'utf8',
      stdio: 'pipe',
      env,
    })

  const clipA = join(mediaDir, 'clipA.mp4')
  const clipB = join(mediaDir, 'clipB.mp4')
  const bgm = join(mediaDir, 'bgm.wav')
  const logo = join(mediaDir, 'logo.svg')

  // clipA: 2.0s (48f @ 24fps), audio pulse at 1.2s..1.3s
  execFileSync('ffmpeg', [
    '-v', 'error',
    '-f', 'lavfi', '-i', 'color=c=red:s=320x180:r=24:d=2',
    '-f', 'lavfi', '-i', "aevalsrc='if(between(t,1.2,1.3),0.4*sin(2*PI*880*t),0)':s=48000:d=2",
    '-c:v', 'libx264', '-pix_fmt', 'yuv420p', '-c:a', 'aac', clipA,
  ])
  // clipB: 1.5s (36f @ 24fps), audio pulse at 0.5s..0.6s
  execFileSync('ffmpeg', [
    '-v', 'error',
    '-f', 'lavfi', '-i', 'color=c=blue:s=320x180:r=24:d=1.5',
    '-f', 'lavfi', '-i', "aevalsrc='if(between(t,0.5,0.6),0.4*sin(2*PI*440*t),0)':s=48000:d=1.5",
    '-c:v', 'libx264', '-pix_fmt', 'yuv420p', '-c:a', 'aac', clipB,
  ])
  // bgm: 3.0s gentle bed
  execFileSync('ffmpeg', [
    '-v', 'error',
    '-f', 'lavfi', '-i', "aevalsrc='0.05*sin(2*PI*220*t)':s=48000:d=3",
    bgm,
  ])
  writeFileSync(
    logo,
    '<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32"><circle cx="16" cy="16" r="14" fill="white"/></svg>',
  )

  // 1. Probe reports exact metadata
  const probed = JSON.parse(run('probe', clipA, clipB, bgm))
  assert.equal(probed.length, 3)
  assert.deepEqual(probed[0].size, [320, 180])
  assert.deepEqual(probed[0].rate, [24, 1])
  assert.equal(probed[0].frames, 48)
  assert.equal(probed[0].browserPlayable, true)
  assert.ok(probed[0].audio)
  assert.equal(probed[2].kind, 'audio')

  // 2. Import into a fresh film (originals remain intact)
  run('new', name, clipA, clipB, bgm, logo)
  assert.ok(existsSync(clipA))
  assert.ok(existsSync(join(root, 'assets/footage/take1.mp4')))
  assert.ok(existsSync(join(root, 'assets/footage/take2.mp4')))
  assert.ok(existsSync(join(root, 'assets/audio/audio1.wav')))
  assert.ok(existsSync(join(root, 'assets/images/image1.svg')))
  const importedPlan = JSON.parse(run('check', name).trim())
  assert.equal(importedPlan.frames, 84) // 48 + 36

  // 3. Edit: reorder take2 before take1, cut frames 12..24 out of take1, add caption + graphic overlay
  writeFileSync(
    join(root, 'film.ts'),
    `import type { Film, Draw } from '../../engine/project.ts'

const overlay: Draw = (f) => {
  f.ctx.fillStyle = '#ffffff'
  f.ctx.font = 'bold 24px sans-serif'
  f.ctx.fillText('TITLE ' + f.frame, 16, 40)
  f.ctx.drawImage(f.image('image1'), 270, 16, 32, 32)
}

export default {
  size: [320, 180],
  rate: [24, 1],
  assets: {
    take1: { kind: 'video', file: 'footage/take1.mp4' },
    take2: { kind: 'video', file: 'footage/take2.mp4' },
    audio1: { kind: 'audio', file: 'audio/audio1.wav' },
    image1: { kind: 'image', file: 'images/image1.svg' },
  },
  scenes: [
    // take2 first: 24 frames (0.0s..1.0s), pulse at 0.5s -> sample 24,000
    { id: 'broll', frames: 24, clip: { asset: 'take2', from: 0, fit: 'cover' }, draw: overlay },
    // take1 part 1: 12 frames (1.0s..1.5s), source 0..12 (silent)
    { id: 'part1', frames: 12, clip: { asset: 'take1', from: 0 } },
    // skip source frames 12..24; take1 part 2: 24 frames (1.5s..2.5s), source 24..48
    // source pulse at 1.2s is 0.2s past frame 24 -> movie time 1.7s -> sample 81,600
    { id: 'part2', frames: 24, clip: { asset: 'take1', from: 24 } },
  ],
} satisfies Film
`,
  )

  // 4. Stills extraction produces lossless PNGs
  const stillsOut = JSON.parse(run('stills', name, '--at=0,24,48'))
  assert.equal(stillsOut.stills.length, 3)
  for (const png of stillsOut.stills) {
    assert.ok(statSync(png).size > 200)
    assert.deepEqual(readFileSync(png).subarray(0, 4), Buffer.from([0x89, 0x50, 0x4e, 0x47]))
  }

  // 5. Full preview publishes and syncs BOTH reordered & cut audio pulses!
  const previewOut = run('preview', name).trim().split('\n')
  const previewFile = previewOut[previewOut.length - 1]
  assert.ok(existsSync(previewFile))
  const fullPcm = decodeMonoPcm(previewFile)
  const pulse1 = firstPulseSample(fullPcm, 0, 2000)
  const pulse2 = firstPulseSample(fullPcm, 48000, 2000)
  assert.ok(Math.abs(pulse1 - 24000) < 200, 'reordered clipB pulse expected near 24000, got ' + pulse1)
  assert.ok(Math.abs(pulse2 - 81600) < 200, 'cut clipA pulse expected near 81600, got ' + pulse2)

  // 6. Partial --range=24:60 excerpt preserves exact cut sync (pulse2 moves to 0.7s = 33,600)
  const rangeOut = run('preview', name, '--range=24:60').trim().split('\n')
  const rangeFile = rangeOut[rangeOut.length - 1]
  const rangePcm = decodeMonoPcm(rangeFile)
  const rangePulse = firstPulseSample(rangePcm, 0, 2000)
  assert.ok(
    Math.abs(rangePulse - 33600) < 200,
    'excerpt clipA pulse expected near 33600, got ' + rangePulse,
  )

  // 7. Layered background music + clip speed & fades + cross-dissolve + manual visible:false transform
  writeFileSync(
    join(root, 'film.ts'),
    `import type { Film, Draw } from '../../engine/project.ts'

const dissolve: Draw = async (f) => {
  const t = f.ease(0, 0.5)
  const outClip = await f.video('take2', f.seconds)
  const inClip = await f.video('take1', f.clipSeconds!)
  f.drawFit(outClip, 'cover')
  f.ctx.globalAlpha = t
  f.drawFit(inClip, 'cover')
  f.ctx.globalAlpha = 1
}

export default {
  size: [320, 180],
  rate: [24, 1],
  assets: {
    take1: { kind: 'video', file: 'footage/take1.mp4' },
    take2: { kind: 'video', file: 'footage/take2.mp4' },
    audio1: { kind: 'audio', file: 'audio/audio1.wav' },
  },
  audio: [
    { asset: 'audio1', at: 0, volume: 0.3, fadeIn: 0.4, fadeOut: 0.4 },
  ],
  scenes: [
    { id: 'fast', frames: 24, clip: { asset: 'take1', from: 0, speed: 2, volume: 0.8, fadeOut: 0.1 } },
    { id: 'xfade', frames: 12, clip: { asset: 'take1', from: 24, visible: false, fadeIn: 0.2 }, draw: dissolve },
  ],
} satisfies Film
`,
  )
  const layeredOut = run('export', name).trim().split('\n')
  const layeredFile = layeredOut[layeredOut.length - 1]
  const layeredPcm = decodeMonoPcm(layeredFile)
  assert.ok(Math.abs(layeredPcm.length - 72000) < 1800, '1.5s output should have ~72000 samples')
  assert.ok(firstPulseSample(layeredPcm, 0, 200) >= 0, 'layered audio should not be silent')

  // 8. Clip exceeding video duration fails cleanly at assets stage with actionable max-frames hint
  writeFileSync(
    join(root, 'film.ts'),
    `import type { Film } from '../../engine/project.ts'
export default {
  size: [320, 180],
  rate: [24, 1],
  assets: { take2: { kind: 'video', file: 'footage/take2.mp4' } },
  scenes: [{ id: 'too_long', frames: 60, clip: { asset: 'take2', from: 0 } }],
} satisfies Film
`,
  )
  assert.throws(() => run('check', name))
  const boundsReport = JSON.parse(
    readFileSync(join(envDir, 'build', name, 'report.json'), 'utf8'),
  ) as BuildReport
  assert.equal(boundsReport.ok, false)
  assert.equal(boundsReport.failure?.stage, 'assets')
  assert.equal(boundsReport.failure?.scene, 'too_long')
  assert.equal(boundsReport.failure?.asset, 'take2')
  assert.match(boundsReport.failure?.message ?? '', /exceeding video duration/)
})

test('compilation failures write structured report.json and preserve the working preview', async (t) => {
  const name = 'test-' + randomUUID()
  const root = join('films', name)
  const envDir = mkdtempSync(join(tmpdir(), 'edit-fail-'))
  t.after(() => {
    rmSync(root, { recursive: true, force: true })
    rmSync(envDir, { recursive: true, force: true })
  })
  const env = isolatedEnv(envDir)
  const run = (...args: string[]) =>
    execFileSync(process.execPath, ['engine/cli.ts', ...args], {
      encoding: 'utf8',
      stdio: 'pipe',
      env,
    })

  run('new', name)
  writeFileSync(
    join(root, 'film.ts'),
    `import type { Film } from '../../engine/project.ts'
export default {
  size: [160, 90],
  rate: [24, 1],
  scenes: [{ id: 'ok', frames: 6, draw: ({ ctx, width, height }) => { ctx.fillStyle = '#112233'; ctx.fillRect(0, 0, width, height) } }],
} satisfies Film
`,
  )
  const okLines = run('preview', name).trim().split('\n')
  const workingPreview = okLines[okLines.length - 1]
  const beforeFiles = readdirSync(join(envDir, 'previews'))
  assert.equal(beforeFiles.length, 1)

  // Introduce a TypeScript error
  writeFileSync(
    join(root, 'film.ts'),
    `import type { Film } from '../../engine/project.ts'
const broken: number = 'not a number'
export default { size: [160, 90], rate: [24, 1], scenes: [{ id: 'ok', frames: broken, draw: () => {} }] } satisfies Film
`,
  )
  assert.throws(() => run('preview', name))

  // Working preview must remain untouched!
  assert.deepEqual(readdirSync(join(envDir, 'previews')), beforeFiles)
  assert.ok(existsSync(workingPreview))

  // Report must contain structured failure with file, line and column
  const report = JSON.parse(readFileSync(join(envDir, 'build', name, 'report.json'), 'utf8')) as BuildReport
  assert.equal(report.ok, false)
  assert.equal(report.status, 'failed')
  assert.equal(report.published, false)
  assert.equal(report.failure?.stage, 'typecheck')
  assert.equal(report.failure?.line, 2)
  assert.ok(report.failure?.file?.endsWith('film.ts'))
})

test('stale preview finishing late never replaces a newer preview, and export tracks review match', async (t) => {
  const name = 'test-' + randomUUID()
  const root = join('films', name)
  const envDir = mkdtempSync(join(tmpdir(), 'edit-stale-'))
  t.after(() => {
    rmSync(root, { recursive: true, force: true })
    rmSync(join('output/films', name), { recursive: true, force: true })
    rmSync(envDir, { recursive: true, force: true })
  })
  const env = isolatedEnv(envDir)
  const run = (...args: string[]) =>
    execFileSync(process.execPath, ['engine/cli.ts', ...args], {
      encoding: 'utf8',
      stdio: 'pipe',
      env,
    })

  run('new', name)
  // Version 1: deliberately slow (160ms per frame * 16 frames ~= 2.6s)
  writeFileSync(
    join(root, 'film.ts'),
    `import type { Film } from '../../engine/project.ts'
export default {
  size: [160, 90],
  rate: [24, 1],
  scenes: [{
    id: 'slow',
    frames: 16,
    draw: async ({ ctx, width, height }) => {
      await new Promise((r) => setTimeout(r, 160))
      ctx.fillStyle = '#cc2222'
      ctx.fillRect(0, 0, width, height)
    },
  }],
} satisfies Film
`,
  )

  // Start slow preview #1 asynchronously
  const slow = spawn(process.execPath, ['engine/cli.ts', 'preview', name], {
    env,
    stdio: ['ignore', 'pipe', 'pipe'],
  })
  let slowStderr = ''
  slow.stderr.on('data', (c) => {
    slowStderr += c.toString()
  })
  const slowDone = new Promise<number | null>((resolve) => slow.once('close', resolve))

  // Wait until preview #1 has claimed sequence 1 and finished boundary checks (plan.json written)
  const planPath = join(envDir, 'build', name, 'plan.json')
  const deadline = Date.now() + 15_000
  while (!existsSync(planPath)) {
    if (Date.now() > deadline) throw new Error('Slow preview did not start in time: ' + slowStderr)
    await new Promise((r) => setTimeout(r, 50))
  }

  // Now edit the film to fast Version 2 and publish preview #2 BEFORE #1 finishes!
  writeFileSync(
    join(root, 'film.ts'),
    `import type { Film } from '../../engine/project.ts'
export default {
  size: [160, 90],
  rate: [24, 1],
  scenes: [{
    id: 'fast',
    frames: 6,
    draw: ({ ctx, width, height }) => {
      ctx.fillStyle = '#22cc44'
      ctx.fillRect(0, 0, width, height)
    },
  }],
} satisfies Film
`,
  )
  const fastLines = run('preview', name).trim().split('\n')
  const fastPreview = fastLines[fastLines.length - 1]
  assert.ok(existsSync(fastPreview))

  // Wait for slow preview #1 to finish AFTER preview #2
  const slowCode = await slowDone
  assert.equal(slowCode, 0)
  assert.match(slowStderr, /Stale preview skipped/)

  // Previews folder must contain ONLY preview #2 — preview #1 was rejected!
  const publishedFiles = readdirSync(join(envDir, 'previews'))
  assert.equal(publishedFiles.length, 1)
  assert.match(publishedFiles[0], /^000002-/)

  // Report must still belong to preview #2 (not overwritten by stale #1)
  const reportAfterRace = JSON.parse(
    readFileSync(join(envDir, 'build', name, 'report.json'), 'utf8'),
  ) as BuildReport
  assert.equal(reportAfterRace.sequence, 2)
  assert.equal(reportAfterRace.published, true)

  // Export with --require-reviewed succeeds because inputs match preview #2
  const exportLines = run('export', name, '--require-reviewed').trim().split('\n')
  const exportFile = exportLines[exportLines.length - 1]
  assert.ok(existsSync(exportFile))
  const exportReport = JSON.parse(
    readFileSync(join(envDir, 'build', name, 'report.json'), 'utf8'),
  ) as BuildReport
  assert.equal(exportReport.review.matchesReviewedPreview, true)
  assert.equal(exportReport.review.reviewedFullFilm, true)

  // Modify film without re-previewing -> --require-reviewed must reject!
  writeFileSync(
    join(root, 'film.ts'),
    `import type { Film } from '../../engine/project.ts'
export default {
  size: [160, 90],
  rate: [24, 1],
  scenes: [{
    id: 'fast',
    frames: 6,
    draw: ({ ctx, width, height }) => {
      ctx.fillStyle = '#2244cc'
      ctx.fillRect(0, 0, width, height)
    },
  }],
} satisfies Film
`,
  )
  assert.throws(() => run('export', name, '--require-reviewed'), /changed since the last published preview/)
})
