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
  writeFileSync,
} from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import type { TestContext } from 'node:test'
// One disposable dependency cache for the suite, including the examples.
const cache = mkdtempSync(join(tmpdir(), 'edit-cache-'))
process.env.CARGO_BUILD_BUILD_DIR = cache
test.after(() => rmSync(cache, { recursive: true, force: true }))
const cli = join(process.cwd(), 'build/cargo/debug/edit')

interface BuildReport {
  ok: boolean
  status: 'passed' | 'failed' | 'stale'
  sequence: number
  published: boolean
  latestPreview: { fullFilm: boolean; matchesInputs: boolean }
  failure?: {
    stage: string
    message: string
    file?: string
    line?: number
    scene?: string
    asset?: string
  }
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

function project(t: TestContext) {
  const temp = mkdtempSync(join(tmpdir(), 'edit test-'))
  t.after(() => rmSync(temp, { recursive: true, force: true }))
  const root = join(temp, 'movie')
  const run = (...args: string[]) =>
    execFileSync(cli, args, {
      cwd: args[0] === 'init' || args[0] === 'probe' ? process.cwd() : join(root, 'src'),
      encoding: 'utf8',
      stdio: 'pipe',
    })
  return { root, temp, run }
}

test('Edit crates are not film projects', () => {
  for (const cwd of ['cli', 'film']) {
    assert.throws(() => execFileSync(cli, ['check'], { cwd, stdio: 'pipe' }), /No Edit project/)
  }
})

test('build scripts can watch directories and include generated Rust', (t) => {
  const { root, run } = project(t)
  run('init', root)
  writeFileSync(join(root, 'build.rs'), `fn main() {
    println!("cargo:rerun-if-changed=assets/fonts");
    println!("cargo:rerun-if-changed=optional.txt");
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    std::fs::write(out.join("frames.rs"), "48").unwrap();
  }`)
  const src = join(root, 'src/main.rs')
  writeFileSync(src, readFileSync(src, 'utf8').replace('"opening", 72',
    '"opening", include!(concat!(env!("OUT_DIR"), "/frames.rs"))'))
  assert.equal(JSON.parse(run('check')).frames, 48)
})

test('the example films pass their checks', () => {
  for (const [name, frames] of [['umbra', 144], ['totality', 420]] as const) {
    const plan = execFileSync(cli, ['check'], { cwd: join('examples', name), encoding: 'utf8' })
    assert.equal(JSON.parse(plan).frames, frames)
  }
})

test('init gives an agent a working project and keeps generated files local', (t) => {
  const { root, run } = project(t)
  assert.throws(() => run('init', root, join(root, 'missing.mp4')))
  assert.equal(existsSync(root), false)
  run('init', root)
  for (const file of [
    'AGENTS.md', 'CLAUDE.md', '.agents/skills/make-video/SKILL.md',
    '.claude/skills/make-video/SKILL.md', 'Cargo.toml', 'Cargo.lock', '.cargo/config.toml',
  ]) assert.ok(statSync(join(root, file)).isFile(), file)
  assert.match(run('guide'), /edit preview/)
  assert.equal(JSON.parse(run('check')).frames, 72)
  const preview = run('preview').trim().split('\n').at(-1)!
  assert.equal(statSync(preview).size > 0, true)
  assert.equal(readdirSync(join(root, 'previews')).length, 1)
  assert.ok(existsSync(join(root, '.edit/target/debug/movie')))
  assert.equal(existsSync(join(root, 'target')), false)
})

test('the shared cache isolates two films with the same package name', (t) => {
  const a = project(t)
  const b = project(t)
  a.run('init', a.root)
  b.run('init', b.root)
  const source = join(b.root, 'src/main.rs')
  writeFileSync(source, readFileSync(source, 'utf8').replace('"opening", 72', '"opening", 48'))
  assert.equal(JSON.parse(a.run('check')).frames, 72)
  assert.equal(JSON.parse(b.run('check')).frames, 48)
  assert.equal(JSON.parse(a.run('check')).frames, 72)
})

test('a fresh film loads footage, a graphic and sync audio, and renders a scene in isolation', async (t) => {
  const { root, run } = project(t)
  const assets = join(root, 'assets')
  run('init', root)
  assert.throws(() => run('init', root))
  assert.match(readFileSync(join(root, 'src/main.rs'), 'utf8'), /opening/)
  assert.match(run('check').toString(), /"frames":72/)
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
    join(root, 'src/main.rs'),
    `
use edit_film::*;
fn main() -> Result<()> { edit_film::main(film) }
pub fn film() -> Film {
    let draw = |f: &Frame| {
        assert_eq!(f.frame, f.global_frame % 24);
        f.draw_fit(&f.video("source", f.global_seconds)?, "fill", 1.0)?;
        f.ctx.set_source_surface(f.image("badge")?, 0.0, 0.0)?;
        f.ctx.paint()?;
        Ok(())
    };
    let mut film = Film::new([160,90], [24,1])
        .asset("source","video","clip.mp4")
        .asset("badge","image","badge.svg")
        .scene(Scene::new("first",24).draw(draw))
        .scene(Scene::new("last",24).draw(draw));
    film.soundtrack = Some("source".into());
    film
}
`,
  )
  const still = () => readFileSync(JSON.parse(run('stills', '--at=25').toString()).stills[0])
  assert.deepEqual(still(), still())
  const out = run('export', '--scene=last').toString().trim().split('\n').at(-1)!
  const first = firstPulseSample(decodeMonoPcm(out))
  assert.ok(
    Math.abs(first - 9600) < 120,
    'audio must start 0.2s into the second scene, got ' + first,
  )
  rmSync(join(assets, 'badge.svg'))
  assert.throws(() => run('check'), /Asset badge/)
})

test('footage import, cuts, reordering, audio sync, layered audio, overlays and stills work end-to-end', async (t) => {
  const { root, run, temp } = project(t)
  const clipA = join(temp, 'clipA.mp4')
  const clipB = join(temp, 'clipB.mp4')
  const bgm = join(temp, 'bgm.wav')
  const logo = join(temp, 'logo.svg')

  // clipA: 2.0s (48f @ 24fps), audio pulse at 1.2s..1.3s
  execFileSync('ffmpeg', [
    '-v',
    'error',
    '-f',
    'lavfi',
    '-i',
    'color=c=red:s=320x180:r=24:d=2',
    '-f',
    'lavfi',
    '-i',
    "aevalsrc='if(between(t,1.2,1.3),0.4*sin(2*PI*880*t),0)':s=48000:d=2",
    '-c:v',
    'libx264',
    '-pix_fmt',
    'yuv420p',
    '-c:a',
    'aac',
    clipA,
  ])
  // clipB: 1.5s (36f @ 24fps), audio pulse at 0.5s..0.6s
  execFileSync('ffmpeg', [
    '-v',
    'error',
    '-f',
    'lavfi',
    '-i',
    'color=c=blue:s=320x180:r=24:d=1.5',
    '-f',
    'lavfi',
    '-i',
    "aevalsrc='if(between(t,0.5,0.6),0.4*sin(2*PI*440*t),0)':s=48000:d=1.5",
    '-c:v',
    'libx264',
    '-pix_fmt',
    'yuv420p',
    '-c:a',
    'aac',
    clipB,
  ])
  // bgm: 3.0s gentle bed
  execFileSync('ffmpeg', [
    '-v',
    'error',
    '-f',
    'lavfi',
    '-i',
    "aevalsrc='0.05*sin(2*PI*220*t)':s=48000:d=3",
    bgm,
  ])
  writeFileSync(
    logo,
    '<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32"><circle cx="16" cy="16" r="14" fill="white"/></svg>',
  )

  // 1. Probe reports exact metadata
  const probed = JSON.parse(
    run('probe', clipA, clipB, bgm, logo, 'examples/umbra/assets/fonts/inter.woff2'),
  )
  assert.equal(probed.length, 5)
  assert.equal(probed[3].kind, 'image')
  assert.deepEqual(probed[3].size, [32, 32])
  assert.equal(probed[4].kind, 'font')
  assert.deepEqual(probed[0].size, [320, 180])
  assert.deepEqual(probed[0].rate, [24, 1])
  assert.equal(probed[0].frames, 48)
  assert.ok(probed[0].audio)
  assert.equal(probed[2].kind, 'audio')

  // 2. Import into a fresh film (originals remain intact)
  run('init', root, clipA, clipB, bgm, logo)
  assert.ok(existsSync(clipA))
  assert.ok(existsSync(join(root, 'assets/footage/take1.mp4')))
  assert.ok(existsSync(join(root, 'assets/footage/take2.mp4')))
  assert.ok(existsSync(join(root, 'assets/audio/audio1.wav')))
  assert.ok(existsSync(join(root, 'assets/images/image1.svg')))
  const importedPlan = JSON.parse(run('check').trim())
  assert.equal(importedPlan.frames, 84) // 48 + 36

  // 3. Edit: reorder take2 before take1, cut frames 12..24 out of take1, add caption + graphic overlay
  writeFileSync(
    join(root, 'src/main.rs'),
    `use edit_film::*;
fn main() -> Result<()> { edit_film::main(film) }
pub fn film() -> Film {
    let mut clip=Clip::new("take2",0);
    clip.fit="cover".into();
    Film::new([320,180],[24,1])
        .asset("take1","video","footage/take1.mp4")
        .asset("take2","video","footage/take2.mp4")
        .asset("audio1","audio","audio/audio1.wav")
        .asset("image1","image","images/image1.svg")
        .scene(Scene::new("broll",24).clip(clip).draw(|f|{
            f.ctx.set_source_rgb(1.,1.,1.);
            f.ctx.set_font_size(24.);
            f.ctx.move_to(16.,40.);
            f.ctx.show_text(&format!("TITLE {}",f.frame))?;
            f.ctx.set_source_surface(f.image("image1")?,270.,16.)?;
            f.ctx.paint()?;
            Ok(())
        }))
        .scene(Scene::new("part1",12).clip(Clip::new("take1",0)))
        .scene(Scene::new("part2",24).clip(Clip::new("take1",24)))
}
`,
  )

  // 4. Stills extraction produces lossless PNGs
  const stillsOut = JSON.parse(run('stills', '--at=0,24,48'))
  assert.equal(stillsOut.stills.length, 3)
  for (const png of stillsOut.stills) {
    assert.ok(statSync(png).size > 200)
    assert.deepEqual(readFileSync(png).subarray(0, 4), Buffer.from([0x89, 0x50, 0x4e, 0x47]))
  }

  // 5. Full preview publishes and syncs BOTH reordered & cut audio pulses!
  const previewOut = run('preview').trim().split('\n')
  const previewFile = previewOut[previewOut.length - 1]
  assert.ok(existsSync(previewFile))
  const fullPcm = decodeMonoPcm(previewFile)
  const pulse1 = firstPulseSample(fullPcm, 0, 2000)
  const pulse2 = firstPulseSample(fullPcm, 48000, 2000)
  assert.ok(
    Math.abs(pulse1 - 24000) < 200,
    'reordered clipB pulse expected near 24000, got ' + pulse1,
  )
  assert.ok(Math.abs(pulse2 - 81600) < 200, 'cut clipA pulse expected near 81600, got ' + pulse2)

  // 6. Partial --range=24:60 excerpt preserves exact cut sync (pulse2 moves to 0.7s = 33,600)
  const rangeOut = run('preview', '--range=24:60').trim().split('\n')
  const rangeFile = rangeOut[rangeOut.length - 1]
  const rangePcm = decodeMonoPcm(rangeFile)
  const rangePulse = firstPulseSample(rangePcm, 0, 2000)
  assert.ok(
    Math.abs(rangePulse - 33600) < 200,
    'excerpt clipA pulse expected near 33600, got ' + rangePulse,
  )

  // 7. Layered background music + clip speed & fades + cross-dissolve + manual visible:false transform
  writeFileSync(
    join(root, 'src/main.rs'),
    `use edit_film::*;
fn main() -> Result<()> { edit_film::main(film) }
pub fn film() -> Film {
    let mut fast=Clip::new("take1",0);
    fast.speed=2.;
    fast.sound.volume=0.8;
    fast.sound.fade_out=0.1;
    let mut fade=Clip::new("take1",24);
    fade.visible=false;
    fade.sound.fade_in=0.2;
    let mut film=Film::new([320,180],[24,1])
        .asset("take1","video","footage/take1.mp4")
        .asset("take2","video","footage/take2.mp4")
        .asset("audio1","audio","audio/audio1.wav")
        .scene(Scene::new("fast",24).clip(fast))
        .scene(Scene::new("xfade",12).clip(fade).draw(|f|{
            f.draw_fit(&f.video("take2",f.seconds)?,"cover",1.)?;
            f.draw_fit(&f.video("take1",f.clip_seconds.unwrap())?,"cover",f.ease(0.,0.5))
        }));
    let mut bed=Track::new("audio1",0,36);
    bed.sound=Sound{volume:0.3,fade_in:0.4,fade_out:0.4};
    film.audio.push(bed);
    film
}
`,
  )
  const layeredOut = run('export').trim().split('\n')
  const layeredFile = layeredOut[layeredOut.length - 1]
  const layeredPcm = decodeMonoPcm(layeredFile)
  assert.ok(Math.abs(layeredPcm.length - 72000) < 1800, '1.5s output should have ~72000 samples')
  assert.ok(firstPulseSample(layeredPcm, 0, 200) >= 0, 'layered audio should not be silent')

  // 8. Clip exceeding video duration fails cleanly at assets stage with actionable max-frames hint
  writeFileSync(
    join(root, 'src/main.rs'),
    `use edit_film::*;
fn main() -> Result<()> { edit_film::main(film) }
pub fn film()->Film{
    Film::new([320,180],[24,1]).asset("take2","video","footage/take2.mp4")
        .scene(Scene::new("too_long",60).clip(Clip::new("take2",0)))
}
`,
  )
  assert.throws(() => run('check'))
  const boundsReport = JSON.parse(
    readFileSync(join(root, '.edit', 'report.json'), 'utf8'),
  ) as BuildReport
  assert.equal(boundsReport.ok, false)
  assert.equal(boundsReport.failure?.stage, 'assets')
  assert.equal(boundsReport.failure?.scene, 'too_long')
  assert.equal(boundsReport.failure?.asset, 'take2')
  assert.match(boundsReport.failure?.message ?? '', /exceeding video duration/)
})

test('compilation failures write structured report.json and preserve the working preview', async (t) => {
  const { root, run } = project(t)
  run('init', root)
  writeFileSync(
    join(root, 'src/main.rs'),
    `use edit_film::*;
fn main() -> Result<()> { edit_film::main(film) }
pub fn film()->Film{
    Film::new([160,90],[24,1]).scene(Scene::new("ok",6).draw(|f|{
        f.ctx.set_source_rgb(0.1,0.2,0.3);
        f.ctx.paint()?;
        Ok(())
    }))
}
`,
  )
  const okLines = run('preview').trim().split('\n')
  const workingPreview = okLines[okLines.length - 1]
  const beforeFiles = readdirSync(join(root, 'previews'))
  assert.equal(beforeFiles.length, 1)

  // Introduce a Rust type error
  writeFileSync(
    join(root, 'src/main.rs'),
    `use edit_film::*;
fn main() -> Result<()> { edit_film::main(film) }
pub fn film()->Film{let broken:u64="invalid"; Film::new([160,90],[24,1])}
`,
  )
  assert.throws(() => run('preview'))

  // Working preview must remain untouched!
  assert.deepEqual(readdirSync(join(root, 'previews')), beforeFiles)
  assert.ok(existsSync(workingPreview))

  // Report must contain structured failure with file, line and column
  const report = JSON.parse(
    readFileSync(join(root, '.edit', 'report.json'), 'utf8'),
  ) as BuildReport
  assert.equal(report.ok, false)
  assert.equal(report.status, 'failed')
  assert.equal(report.published, false)
  assert.equal(report.failure?.stage, 'compile')
  assert.equal(report.failure?.line, 3)
  assert.ok(report.failure?.file?.endsWith('src/main.rs'))
})

test('stale preview finishing late never replaces a newer preview, and export checks the latest preview', async (t) => {
  const { root, run } = project(t)
  run('init', root)
  // Version 1: deliberately slow (160ms per frame * 16 frames ~= 2.6s)
  writeFileSync(
    join(root, 'src/main.rs'),
    `use edit_film::*;
fn main() -> Result<()> { edit_film::main(film) }
pub fn film()->Film{
    Film::new([160,90],[24,1]).scene(Scene::new("slow",16).draw(|f|{
        std::thread::sleep(std::time::Duration::from_millis(160));
        f.ctx.set_source_rgb(0.8,0.1,0.1);
        f.ctx.paint()?;
        Ok(())
    }))
}
`,
  )

  // Start slow preview #1 asynchronously
  const slow = spawn(cli, ['preview'], {
    cwd: root,
    stdio: ['ignore', 'pipe', 'pipe'],
  })
  let slowStderr = ''
  slow.stderr.on('data', (c) => {
    slowStderr += c.toString()
  })
  const slowDone = new Promise<number | null>((resolve) => slow.once('close', resolve))

  // Wait until preview #1 has claimed sequence 1 and finished boundary checks (plan.json written)
  const planPath = join(root, '.edit', 'plan.json')
  const deadline = Date.now() + 15_000
  while (!existsSync(planPath)) {
    if (Date.now() > deadline) throw new Error('Slow preview did not start in time: ' + slowStderr)
    await new Promise((r) => setTimeout(r, 50))
  }

  for (const typo of ['--ranges=0:24', '--range=4:1', '--scene=', '--at=1']) {
    assert.throws(() => run('preview', typo), /Invalid argument/)
  }
  assert.equal(
    JSON.parse(readFileSync(join(root, '.edit', 'sequence.json'), 'utf8')).latestPreviewSequence,
    1,
  )
  // Now edit the film to fast Version 2 and publish preview #2 BEFORE #1 finishes!
  writeFileSync(
    join(root, 'src/main.rs'),
    `use edit_film::*;
fn main() -> Result<()> { edit_film::main(film) }
pub fn film()->Film{
    Film::new([160,90],[24,1]).scene(Scene::new("fast",6).draw(|f|{
        f.ctx.set_source_rgb(0.1,0.8,0.3);
        f.ctx.paint()?;
        Ok(())
    }))
}
`,
  )
  const fastLines = run('preview').trim().split('\n')
  const fastPreview = fastLines[fastLines.length - 1]
  assert.ok(existsSync(fastPreview))

  // Wait for slow preview #1 to finish AFTER preview #2
  const slowCode = await slowDone
  assert.equal(slowCode, 0)
  assert.match(slowStderr, /Stale preview skipped/)

  // Previews folder must contain ONLY preview #2 — preview #1 was rejected!
  const publishedFiles = readdirSync(join(root, 'previews'))
  assert.equal(publishedFiles.length, 1)
  assert.match(publishedFiles[0], /^000002-/)

  // Report must still belong to preview #2 (not overwritten by stale #1)
  const reportAfterRace = JSON.parse(
    readFileSync(join(root, '.edit', 'report.json'), 'utf8'),
  ) as BuildReport
  assert.equal(reportAfterRace.sequence, 2)
  assert.equal(reportAfterRace.published, true)

  // Export with --require-previewed succeeds because inputs match preview #2
  const exportLines = run('export', '--require-previewed').trim().split('\n')
  const exportFile = exportLines[exportLines.length - 1]
  assert.ok(existsSync(exportFile))
  const exportReport = JSON.parse(
    readFileSync(join(root, '.edit', 'report.json'), 'utf8'),
  ) as BuildReport
  assert.equal(exportReport.latestPreview.matchesInputs, true)
  assert.equal(exportReport.latestPreview.fullFilm, true)

  // Modify film without re-previewing -> --require-previewed must reject!
  writeFileSync(
    join(root, 'src/main.rs'),
    `use edit_film::*;
fn main() -> Result<()> { edit_film::main(film) }
pub fn film()->Film{
    Film::new([160,90],[24,1]).scene(Scene::new("fast",6).draw(|f|{
        f.ctx.set_source_rgb(0.1,0.3,0.8);
        f.ctx.paint()?;
        Ok(())
    }))
}
`,
  )
  assert.throws(
    () => run('export', '--require-previewed'),
    /changed since the last published preview/,
  )
})

test('a fractional-rate source seeks to the same picture as sequential rendering', (t) => {
  const { root, run, temp } = project(t)
  const clip = join(temp, 'ntsc.mkv')
  execFileSync('ffmpeg', [
    '-v',
    'error',
    '-f',
    'lavfi',
    '-i',
    'testsrc2=s=160x90:r=30000/1001:d=5',
    '-c:v',
    'libx264',
    '-g',
    '30',
    clip,
  ])
  run('init', root, clip)
  const sample = (indices: string) => {
    const { stills } = JSON.parse(run('stills', '--at=' + indices))
    return execFileSync('ffmpeg', [
      '-v',
      'error',
      '-i',
      stills.at(-1),
      '-pix_fmt',
      'rgb24',
      '-f',
      'rawvideo',
      '-',
    ])
  }
  const isolated = sample('103')
  const sequential = sample(Array.from({ length: 104 }, (_, i) => i).join(','))
  const expected = execFileSync('ffmpeg', [
    '-v',
    'error',
    '-i',
    clip,
    '-vf',
    'select=eq(n\\,103)',
    '-frames:v',
    '1',
    '-pix_fmt',
    'bgra',
    '-f',
    'rawvideo',
    '-',
  ])
  assert.ok(isolated.equals(sequential), 'isolated and sequential frames differ')
  for (let i = 0; i < 160 * 90; i++) {
    assert.equal(isolated[3 * i], expected[4 * i + 2])
    assert.equal(isolated[3 * i + 1], expected[4 * i + 1])
    assert.equal(isolated[3 * i + 2], expected[4 * i])
  }
})

test('a panic during drawing identifies the scene and leaves no partial preview', (t) => {
  const { root, run } = project(t)
  run('init', root)
  writeFileSync(
    join(root, 'src/main.rs'),
    `use edit_film::*;
fn main() -> Result<()> { edit_film::main(film) }
pub fn film() -> Film {
    Film::new([160, 90], [24, 1]).scene(Scene::new("opening", 5).draw(|f| {
        if f.frame == 2 { panic!("bad drawing"); }
        Ok(())
    }))
}
`,
  )
  assert.throws(() => run('preview'), /bad drawing/)
  const report = JSON.parse(readFileSync(join(root, '.edit', 'report.json'), 'utf8'))
  assert.equal(report.failure.stage, 'render')
  assert.equal(report.failure.scene, 'opening')
  assert.equal(report.failure.frame, 2)
  assert.deepEqual(readdirSync(join(root, 'previews')), [])
})

test('editing an imported module during rendering leaves a failed publish check', (t) => {
  const { root, run } = project(t)
  run('init', root)
  writeFileSync(join(root, 'src/helper.rs'), 'pub const VALUE: u64 = 1;')
  writeFileSync(
    join(root, 'src/main.rs'),
    `use edit_film::*;
fn main() -> Result<()> { edit_film::main(film) }
mod helper;
pub fn film() -> Film {
    Film::new([160,90],[24,1]).scene(Scene::new("opening",3).draw(|f|{
        if f.frame == helper::VALUE {
            std::fs::write("src/helper.rs","pub const VALUE: u64 = 2;")?;
        }
        Ok(())
    }))
}`,
  )
  run('preview')
  const report = JSON.parse(readFileSync(join(root, '.edit', 'report.json'), 'utf8'))
  assert.equal(report.status, 'stale')
  assert.equal(report.published, false)
  assert.equal(report.checks.at(-1).name, 'publish')
  assert.equal(report.checks.at(-1).status, 'failed')
  assert.equal(report.checks.at(-1).detail, report.failure.message)
  assert.deepEqual(readdirSync(join(root, 'previews')), [])
})

test('deep audio trims preserve the pulse and a one-frame AAC excerpt verifies', (t) => {
  const { root, run } = project(t)
  run('init', root)
  execFileSync('ffmpeg', [
    '-v',
    'error',
    '-f',
    'lavfi',
    '-i',
    "aevalsrc='if(between(t,7.2,7.3),0.4,0)':s=48000:d=9",
    join(root, 'assets', 'pulse.wav'),
  ])
  writeFileSync(
    join(root, 'src/main.rs'),
    `use edit_film::*;
fn main() -> Result<()> { edit_film::main(film) }
pub fn film()->Film {
    let mut track=Track::new("pulse",0,60);
    track.from=420;
    Film::new([160,90],[60,1]).asset("pulse","audio","pulse.wav")
        .scene(Scene::new("only",60).draw(|_|Ok(()))).audio(track)
}`,
  )
  const file = run('export').trim().split('\n').at(-1)!
  const pulse = firstPulseSample(decodeMonoPcm(file))
  assert.ok(Math.abs(pulse - 9600) < 120, 'pulse at ' + pulse)
  const short = run('preview', '--range=12:13').trim().split('\n').at(-1)!
  assert.ok(existsSync(short))
})

test('three simultaneous videos and one title keep their own clocks over five cuts', (t) => {
  const { root, run } = project(t)
  run('init', root)
  const width = 160, height = 96, bytes = width * height * 3
  // Every source frame has a known colour. Only the green camera has sound.
  for (const [channel, name] of ['base', 'green', 'blue'].entries()) {
    const input = Buffer.alloc(bytes * 48)
    for (let i = 0; i < 48; i++) {
      const rgb = Buffer.alloc(3)
      rgb[channel] = [50 + 40 * Math.floor(i / 8), 60 + 4 * i, 240 - 6 * i][channel]
      input.fill(rgb, i * bytes, (i + 1) * bytes)
    }
    const pulse = ['-f', 'lavfi', '-i', "aevalsrc='if(between(t,0.5,0.55),0.4*sin(2*PI*880*t),0)':s=48000:d=2"]
    execFileSync('ffmpeg', [
      '-v', 'error', '-f', 'rawvideo', '-pixel_format', 'rgb24', '-video_size', '160x96',
      '-framerate', '24', '-i', 'pipe:0', ...(channel === 1 ? pulse : []),
      '-c:v', 'libx264', '-crf', '10', '-pix_fmt', 'yuv420p', '-c:a', 'aac',
      join(root, 'assets', name + '.mp4'),
    ], { input })
  }
  execFileSync('ffmpeg', [
    '-v', 'error', '-f', 'lavfi', '-i', 'color=blue@0.5:s=160x96:r=24:d=1,format=argb',
    '-c:v', 'qtrle', join(root, 'assets', 'alpha.mov'),
  ])
  const source = `use edit_film::*;
fn main() -> Result<()> { edit_film::main(film) }
fn film() -> Film {
    let mut film = Film::new([160,96],[24,1])
        .asset("base","video","base.mp4")
        .asset("green","video","green.mp4")
        .asset("blue","video","blue.mp4")
        .asset("alpha","video","alpha.mov")
        .asset("Inter","font","fonts/inter.woff2");
    for i in 0..5 {
        film=film.scene(Scene::new(&format!("cut{i}"),8).clip(Clip::new("base",i*8)));
    }
    let mut blue=Clip::new("blue",1);
    blue.speed=0.5;
    blue.fit="cover".into();
    film.layer(Layer::new("inset",2,32).clip(Clip::new("green",3)).rect([0,0,80,48]))
        .layer(Layer::new("blend",6,24).clip(blue).rect([48,0,80,48]).opacity(0.5).draw(|f|{
            assert_eq!(f.clip_seconds.unwrap(), (1. + f.frame as f64*0.5)/24.);
            f.ctx.set_source_rgb(1.,1.,1.);
            f.ctx.rectangle(0.,0.,16.,16.);
            f.ctx.fill()?;
            Ok(())
        }))
        .layer(Layer::new("transparent",17,1).clip(Clip::new("alpha",0)))
        .layer(Layer::new("title",1,38).rect([0,64,160,32]).draw(|f|{
            assert_eq!((f.frame + 1, f.frames, f.total_frames), (f.global_frame, 38, 40));
            assert_eq!((f.width,f.height), (160.,32.));
            let c=&f.ctx;
            c.set_source_rgb(1.,1.,1.);
            c.rectangle(3.*f.frame as f64,0.,12.,10.);
            c.fill()?;
            c.set_font_face(f.font("Inter")?);
            c.set_font_size(16.);
            c.move_to(4.,28.);
            c.show_text("Caption")?;
            Ok(())
        }))
}`
  const main = join(root, 'src/main.rs')
  writeFileSync(main, source)
  const plan = JSON.parse(run('check'))
  assert.equal(plan.frames, 40)
  assert.deepEqual(plan.layers.map((l: { start: number, end: number }) => [l.start, l.end]),
    [[2,34], [6,30], [17,18], [1,39]])
  const rgb = (file: string) => execFileSync('ffmpeg', [
    '-v', 'error', '-i', file, '-vf', 'scale=160:96:flags=neighbor',
    '-pix_fmt', 'rgb24', '-f', 'rawvideo', '-',
  ], { maxBuffer: 4 << 20 })
  const verify = (frames: Buffer, start: number, end: number, tolerance: number) => {
    assert.equal(frames.length, bytes * (end - start))
    for (let i = start; i < end; i++) {
      const check = (x: number, y: number, expected: number[]) => {
        const pos = bytes * (i - start) + (y * width + x) * 3
        const got = [...frames.subarray(pos, pos + 3)]
        assert.ok(got.every((n, j) => Math.abs(n - expected[j]) <= tolerance),
          `frame ${i} at ${x},${y} expected ${expected}, got ${got}`)
      }
      const red = 50 + 40 * Math.floor(i / 8)
      const green = 60 + 4 * (i - 2 + 3)
      const blue = 240 - 6 * (1 + Math.floor((i - 6) / 2))
      const base = [red, 0, 0]
      const left = i >= 2 && i < 34 ? [0, green, 0] : base
      if (i === 17) {
        check(144, 24, [red / 2, 0, 127])
        check(24, 24, [0, green / 2, 127])
      } else {
        check(144, 24, base)
        check(24, 24, left)
        check(64, 24, i >= 6 && i < 30 ? [0, green / 2, blue / 2] : left)
        check(56, 8, i >= 6 && i < 30 ? [127, 127 + green / 2, 127] : left)
      }
      check(3 * (i - 1) + 6, 68, i >= 1 && i < 39 ? [255, 255, 255] : base)
    }
  }
  const stills = JSON.parse(run('stills', '--at=7,8,17,30'))
  for (const [i, path] of stills.stills.entries()) {
    const frame = stills.frames[i]
    verify(rgb(path), frame, frame + 1, 6)
  }
  const excerpt = run('preview', '--range=7:35').trim().split('\n').at(-1)!
  verify(rgb(excerpt), 7, 35, 22)
  assert.ok(Math.abs(firstPulseSample(decodeMonoPcm(excerpt), 0, 1000) - 8000) < 200)
  const exported = run('export').trim().split('\n').at(-1)!
  verify(rgb(exported), 0, 40, 14)
  assert.ok(Math.abs(firstPulseSample(decodeMonoPcm(exported), 0, 1000) - 22000) < 200)
  // An opaque cover should avoid running either hidden callback. Reuse blue at
  // two different offsets and verify both pictures on the short export path.
  writeFileSync(main, `use edit_film::*;
fn main() -> Result<()> { edit_film::main(film) }
fn film() -> Film {
    Film::new([160,96],[24,1])
        .asset("blue","video","blue.mp4")
        .scene(Scene::new("under",4).draw(|_| unreachable!()))
        .layer(Layer::new("lower",0,4).draw(|_| unreachable!()))
        .layer(Layer::new("whole",0,4).clip(Clip::new("blue",0)))
        .layer(Layer::new("corner",2,2).clip(Clip::new("blue",34)).rect([0,0,80,48]))
        .layer(Layer::new("invisible",0,4).opacity(0.).draw(|_| unreachable!()))
}`)
  const covered = rgb(run('export').trim().split('\n').at(-1)!)
  assert.equal(covered.length, 4 * bytes)
  // The first two frames have only the full-frame cover. The inset must
  // occupy the whole rectangle as soon as it appears on frame two.
  const corner = (i: number) => covered[i * bytes + (40 * width + 72) * 3 + 2]
  assert.ok(corner(0) > 220 && corner(1) > 220)
  assert.ok(corner(2) < 55 && corner(3) < 55)
  const short = rgb(run('export', '--range=2:4').trim().split('\n').at(-1)!)
  assert.equal(short.length, 2 * bytes)
  assert.ok(short[(24 * width + 24) * 3 + 2] < 55)
  assert.ok(short[(24 * width + 104) * 3 + 2] > 210)
  writeFileSync(main, source.replace('new("green",3)', 'new("green",20)'))
  assert.throws(() => run('check'), /inset exceeding video duration/)
})
