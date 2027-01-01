import { execFileSync, spawn, type ChildProcess } from 'node:child_process'
import {
  mkdtempSync,
  mkdirSync,
  readFileSync,
  renameSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { expect, test } from '@playwright/test'

const workspace = mkdtempSync(join(tmpdir(), 'edit-monitor-'))
const previews = join(workspace, 'previews')
let server: ChildProcess
let url: string

test.beforeAll(async () => {
  execFileSync(resolve('build/cargo/debug/edit'), ['init', workspace])
  mkdirSync(previews, { recursive: true })
  server = spawn(resolve('build/cargo/debug/edit'), ['play', '--files', '--port=0'], {
    cwd: workspace,
  })
  url = await new Promise<string>((resolve, reject) => {
    server.once('error', reject)
    server.once('exit', () => reject(new Error('Server unavailable')))
    server.stdout!.once('data', (chunk) => resolve(chunk.toString().trim().split(' ').at(-1)))
  })
})
test.afterAll(() => {
  server?.kill()
  rmSync(workspace, { recursive: true, force: true })
})

function render(name: string, seconds: number) {
  const temp = join(previews, '.' + name)
  execFileSync('ffmpeg', [
    '-v',
    'error',
    '-f',
    'lavfi',
    '-i',
    'testsrc2=size=640x360:rate=24',
    '-f',
    'lavfi',
    '-i',
    'anullsrc=r=48000',
    '-t',
    String(seconds),
    '-c:v',
    'libx264',
    '-c:a',
    'aac',
    temp,
  ])
  renameSync(temp, join(previews, name))
}

test('completed renders replace the preview automatically and support reference copying', async ({
  page,
  request,
}) => {
  await page.goto(url)
  await expect(page.getByText('Waiting for a preview')).toBeVisible()
  await expect(page.locator('input,textarea')).toHaveCount(0)
  const picker = page.getByRole('button', { name: 'Copy reference' })
  await picker.click()
  await page.keyboard.press('Escape')
  await expect(picker).toHaveAttribute('aria-pressed', 'false')
  // Keep test references off the system clipboard.
  await page.evaluate(() => {
    navigator.clipboard.writeText = async text => { document.body.dataset.copied = text }
  })
  render('review-1.mp4', 4)
  const video = page.locator('video:visible')
  await expect(video).toHaveJSProperty('duration', 4)
  await expect(page.getByRole('button', { name: 'Play' })).toBeVisible()
  await expect(page.getByRole('complementary')).toHaveCount(0)
  await page.getByRole('button', { name: 'Enter fullscreen' }).click()
  await expect.poll(() => page.evaluate(() => !!document.fullscreenElement)).toBe(true)
  await picker.click()
  await video.click()
  await expect(page.getByRole('status')).toHaveText('Reference copied')
  await expect(page.locator('body')).toHaveAttribute('data-copied', /Picture point .*640×360/)
  await expect(video).toHaveJSProperty('paused', true)
  await page.getByRole('button', { name: 'Exit fullscreen' }).click()
  await expect.poll(() => page.evaluate(() => !!document.fullscreenElement)).toBe(false)
  await page.keyboard.press('Space')
  await expect.poll(() => video.evaluate((v) => v.currentTime)).toBeGreaterThan(0)
  await video.click()
  await expect(video).toHaveJSProperty('paused', true)
  await page.getByRole('slider').fill('1.5')
  await expect(video).toHaveJSProperty('currentTime', 1.5)
  await picker.click()
  await page.getByRole('slider').click()
  await expect(page.locator('body')).toHaveAttribute('data-copied', /Playback position.*Playback 1.500s/s)
  await expect(video).toHaveJSProperty('currentTime', 1.5)
  await page.getByRole('button', { name: 'Play' }).click({ modifiers: ['ControlOrMeta'] })
  await expect(page.locator('body')).toHaveAttribute('data-copied', /Edit · Play\nweb\/src\/Player.tsx.*button.play/)
  await expect(video).toHaveJSProperty('paused', true)
  const bytes = await request.get(url + 'api/media/review-1.mp4', {
    headers: { Range: 'bytes=0-63' },
  })
  expect(bytes.status()).toBe(206)
  expect((await bytes.body()).length).toBe(64)
  writeFileSync(join(previews, 'broken.mp4'), 'invalid')
  await expect(page.getByRole('alert')).toContainText('Showing the previous preview')
  await expect(video).toHaveAttribute('src', '/api/media/review-1.mp4')
  render('review-2.mp4', 3)
  await expect(video).toHaveAttribute('src', '/api/media/review-2.mp4')
  await expect(video).toHaveJSProperty('currentTime', 1.5)
  await expect(page.getByRole('alert')).toHaveCount(0)
  await expect(page.locator('textarea,input[type=file]')).toHaveCount(0)
})

test('source files, temporary files and symlinks are excluded', async ({ request }) => {
  writeFileSync(join(workspace, 'source.mp4'), 'private')
  writeFileSync(join(previews, '.staging.mp4'), 'partial')
  symlinkSync(join(workspace, 'source.mp4'), join(previews, 'link.mp4'))
  for (const name of ['source.mp4', '.staging.mp4', 'link.mp4']) {
    expect((await request.get(url + 'api/media/' + name)).status()).toBe(404)
  }
  const { name } = await (await request.get(url + 'api/preview')).json()
  expect(['link.mp4', '.staging.mp4']).not.toContain(name)
  expect((await request.get(url + 'Cargo.toml')).status()).toBe(404)
})

test('published details stay with their render until a new file plays', async ({ page }) => {
  const source = join(workspace, 'src/main.rs')
  execFileSync('ffmpeg', ['-v', 'error', '-f', 'lavfi', '-i', 'anullsrc=r=48000', '-t', '3',
    join(workspace, 'assets/audio/bed.wav')])
  writeFileSync(source, readFileSync(source, 'utf8').replace('.scene(',
    '.asset("bed", "audio", "audio/bed.wav").soundtrack("bed").scene('))
  execFileSync(resolve('build/cargo/debug/edit'), ['preview', '--range=24:60'], { cwd: workspace })
  await page.goto(url)
  const panel = page.getByRole('complementary')
  await expect(panel).toContainText('inter.woff2')
  await expect(panel).toContainText('Opening')
  await expect(panel).toContainText('bed.wav')
  await expect(panel).toContainText('Soundtrack')
  const timeline = page.getByRole('region', { name: 'Timeline' })
  await expect(timeline.locator('[data-kind="Audio"] .segment')).toHaveAttribute('data-reference',
    /soundtrack.*assets\/audio\/bed.wav.*00:00.000 – 00:01.500.*frames \[24, 60\)/)
  await expect(timeline.locator('[data-kind="Scenes"] .segment')).toContainText('Opening')
  await page.setViewportSize({ width: 390, height: 844 })
  expect(await page.evaluate(() => document.body.scrollWidth)).toBe(390)
  await page.evaluate(() => {
    navigator.clipboard.writeText = async text => { document.body.dataset.copied = text }
  })
  await page.getByRole('slider').fill('0.5')
  await page.getByRole('button', { name: 'Copy reference' }).click()
  await page.locator('video:visible').click()
  await expect(page.locator('body')).toHaveAttribute('data-copied',
    /Playback 0.500s.*Film frame 36 \(1.500s\).*Current scene "opening".*1920×1080/s)
  await page.evaluate(() => {
    navigator.clipboard.writeText = async () => { throw new Error('Denied') }
  })
  await page.getByRole('button', { name: 'Copy reference' }).click()
  await panel.getByText('bed.wav').click()
  await expect(page.getByRole('textbox')).toHaveValue(/assets\/audio\/bed.wav.*DetailsPanel.tsx/s)
  await page.keyboard.press('Escape')
  await expect(page.getByRole('textbox')).toHaveCount(0)
  writeFileSync(join(previews, 'unplayable.mp4'), 'invalid')
  await expect(page.getByRole('alert')).toContainText('Showing the previous preview')
  await expect(panel).toContainText('inter.woff2')
  render('external.mp4', 2)
  await expect(page.locator('video:visible')).toHaveAttribute('src', '/api/media/external.mp4')
  await expect(panel).toHaveCount(0)
  await expect(timeline).toHaveCount(0)
})
