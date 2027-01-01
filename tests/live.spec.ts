import { expect, test } from '@playwright/test'
import { execFileSync, spawn } from 'node:child_process'
import { mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync, existsSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'

const edit = resolve('build/cargo/debug/edit')

test('live playback, seeks, audio, proxies, hot reload and recovery without publishing', async ({
  page,
}) => {
  test.setTimeout(150_000)
  const dir = mkdtempSync(join(tmpdir(), 'edit-live-'))
  const project = join(dir, 'film')
  const video = join(dir, 'take.mp4')
  execFileSync('ffmpeg', [
    '-v',
    'error',
    '-f',
    'lavfi',
    '-i',
    'color=red:size=1280x720:rate=24',
    '-f',
    'lavfi',
    '-i',
    'sine=frequency=440:sample_rate=48000',
    '-t',
    '4',
    '-c:v',
    'libx264',
    '-c:a',
    'aac',
    video,
  ])
  execFileSync(edit, ['init', project, video])
  const server = spawn(edit, ['play', '--port=0'], { cwd: project })
  let diagnostics = ''
  server.stderr.on('data', (b) => (diagnostics += b))
  try {
    const url = await new Promise<string>((resolve, reject) => {
      server.once('error', reject)
      server.once('exit', () => reject(new Error('Live server unavailable')))
      server.stdout.once('data', (b) => resolve(b.toString().trim().split(' ').at(-1)))
    })
    const canvas = page.locator('canvas')
    const slider = page.getByRole('slider')
    const alert = page.getByRole('alert')
    await page.addInitScript(() => {
      const start = AudioBufferSourceNode.prototype.start
      AudioBufferSourceNode.prototype.start = function (...args) {
        const samples = this.buffer?.getChannelData(0)
        if (samples && samples.some((s) => Math.abs(s) > 0.01)) {
          document.body.dataset.audio = String(Number(document.body.dataset.audio ?? 0) + 1)
        }
        start.apply(this, args)
      }
    })
    await page.goto(url)
    await expect(canvas).toHaveAttribute('data-frame', '0', { timeout: 120_000 })
    await expect(slider).toHaveAttribute('max', '4')
    await expect(page.locator('video')).toHaveCount(0)
    const pixel = () =>
      canvas.evaluate((canvas) => {
        const copy = document.createElement('canvas').getContext('2d')!
        copy.drawImage(canvas, 0, 0, 1, 1)
        return Array.from(copy.getImageData(0, 0, 1, 1).data)
      })
    expect((await pixel())[0]).toBeGreaterThan(230)
    // A browser without WebGL must be able to display the same revision.
    const fallback = await page.context().newPage()
    await fallback.addInitScript(() => {
      const original = HTMLCanvasElement.prototype.getContext
      Object.defineProperty(HTMLCanvasElement.prototype, 'getContext', {
        value(type: string, ...args: unknown[]) {
          return type === 'webgl2' ? null : Reflect.apply(original, this, [type, ...args])
        },
      })
    })
    await fallback.goto(url)
    const software = fallback.locator('canvas')
    await expect(software).toHaveAttribute('data-frame', '0')
    expect(
      await software.evaluate((c) => c.getContext('2d')!.getImageData(5, 5, 1, 1).data[0]),
    ).toBeGreaterThan(230)
    await fallback.close()
    await page.keyboard.press('Space')
    await expect
      .poll(async () => Number(await canvas.getAttribute('data-frame')))
      .toBeGreaterThan(14)
    await expect
      .poll(async () => Number(await page.locator('body').getAttribute('data-audio')))
      .toBeGreaterThan(1)
    await canvas.click()
    await expect(page.getByRole('button', { name: 'Play' })).toBeVisible()
    await slider.fill('3')
    await slider.fill('0.5')
    await slider.fill('2')
    await expect(canvas).toHaveAttribute('data-frame', '48')
    await expect
      .poll(
        () =>
          readdirSync(join(project, '.edit/proxies')).filter((f) => /^[a-f0-9]+\.mp4$/.test(f))
            .length,
      )
      .toBe(1)
    const source = join(project, 'src/main.rs')
    const film = readFileSync(source, 'utf8')
    writeFileSync(source, 'this is not valid rust')
    await expect(alert).toBeVisible({ timeout: 15_000 })
    await slider.fill('1.5')
    await expect(canvas).toHaveAttribute('data-frame', '36')
    writeFileSync(
      source,
      film.replace(
        '.clip(Clip::new("take1", 0))',
        '.draw(|f| { if f.frame == 48 { panic!("bad frame") } f.ctx.set_source_rgb(0.,1.,0.); f.ctx.paint()?; Ok(()) })',
      ),
    )
    await expect(alert).toHaveCount(0, { timeout: 15_000 })
    await expect.poll(async () => (await pixel())[1]).toBeGreaterThan(240)
    await expect(canvas).toHaveAttribute('data-frame', '36')
    await expect(slider).toHaveValue('1.5')
    // Idle prefetch hits the panic first. The renderer must survive it and
    // report the fault only when the user asks for that particular picture.
    await expect.poll(() => diagnostics.includes('bad frame')).toBe(true)
    await expect(alert).toHaveCount(0)
    await slider.fill('2')
    await expect(alert).toContainText('Frame 48')
    await slider.fill('3.75')
    await expect(canvas).toHaveAttribute('data-frame', '90')
    await expect(alert).toHaveCount(0)
    await page.keyboard.press('Space')
    await expect(canvas).toHaveAttribute('data-frame', '95')
    await expect(page.getByRole('button', { name: 'Play' })).toBeVisible()
    expect(readdirSync(join(project, '.edit')).filter((name) => name.startsWith('live-'))).toEqual(
      [],
    )
    expect(existsSync(join(project, 'previews'))).toBe(false)
    expect(existsSync(join(project, '.edit/latest-preview.json'))).toBe(false)
    expect(existsSync(join(project, '.edit/report.json'))).toBe(false)
  } catch (e) {
    console.error(diagnostics)
    throw e
  } finally {
    server.kill()
    rmSync(dir, { recursive: true, force: true })
  }
})
