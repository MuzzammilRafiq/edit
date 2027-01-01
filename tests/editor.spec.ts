import { execFileSync, spawn, type ChildProcess } from 'node:child_process'
import {
  mkdtempSync,
  mkdirSync,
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
  const temp = join(previews, '.staging.mp4')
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

test('only playback is exposed and completed renders replace the preview automatically', async ({
  page,
  request,
}) => {
  await page.goto(url)
  await expect(page.getByText('Waiting for a preview')).toBeVisible()
  await expect(page.locator('input,textarea,button')).toHaveCount(0)
  render('review-1.mp4', 4)
  const video = page.locator('video:visible')
  await expect(video).toHaveJSProperty('duration', 4)
  await expect(page.getByRole('button')).toHaveCount(1)
  await page.keyboard.press('Space')
  await expect.poll(() => video.evaluate((v) => v.currentTime)).toBeGreaterThan(0)
  await video.click()
  await expect(video).toHaveJSProperty('paused', true)
  await page.getByRole('slider').fill('1.5')
  await expect(video).toHaveJSProperty('currentTime', 1.5)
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
