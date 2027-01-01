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
      navigator.clipboard.writeText = async text => { document.body.dataset.copied = text }
      const start = AudioBufferSourceNode.prototype.start
      AudioBufferSourceNode.prototype.start = function (...args) {
        const samples = this.buffer?.getChannelData(0)
        if (samples && samples.some((s) => Math.abs(s) > 0.01)) {
          document.body.dataset.audio = String(Number(document.body.dataset.audio ?? 0) + 1)
        }
        start.apply(this, args)
      }
    })
    await page.emulateMedia({ colorScheme: 'dark' })
    await page.goto(url)
    await expect(canvas).toHaveAttribute('data-frame', '0', { timeout: 120_000 })
    await expect(slider).toHaveAttribute('max', '4')
    await expect(page.locator('video')).toHaveCount(0)
    const panel = page.getByRole('complementary')
    await expect(panel).toContainText('take1.mp4')
    await expect(panel).toContainText('With audio')
    await expect(panel).toContainText('1280 × 720')
    await page.getByRole('button', { name: 'Next frame' }).click()
    await expect(canvas).toHaveAttribute('data-frame', '1')
    // A system theme change must restyle the same player without resetting the playhead.
    const root = page.locator('html')
    await expect(root).toHaveCSS('background-color', 'rgb(16, 16, 18)')
    await expect(panel).toHaveCSS('background-color', 'rgb(25, 25, 28)')
    await page.emulateMedia({ colorScheme: 'light' })
    await expect(root).toHaveCSS('background-color', 'rgb(246, 246, 248)')
    await expect(panel).toHaveCSS('background-color', 'rgb(255, 255, 255)')
    await expect(canvas).toHaveAttribute('data-frame', '1')
    await page.getByRole('button', { name: 'Take1' }).click()
    await expect(canvas).toHaveAttribute('data-frame', '0')
    await page.getByRole('button', { name: 'Hide project details' }).click()
    await expect(panel).toBeHidden()
    await page.getByRole('button', { name: 'Show project details' }).click()
    await page.keyboard.press('f')
    const exit = page.getByRole('button', { name: 'Exit fullscreen' })
    await expect(exit).toHaveCSS('color', 'rgb(215, 215, 221)')
    await page.emulateMedia({ colorScheme: 'dark' })
    await expect(root).toHaveCSS('background-color', 'rgb(16, 16, 18)')
    await expect(exit).toHaveCSS('color', 'rgb(215, 215, 221)')
    await page.keyboard.press('f')
    await expect(page.getByRole('button', { name: 'Enter fullscreen' })).toBeVisible()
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
    await page.getByRole('button', { name: 'Copy reference' }).click()
    const scene = page.getByRole('button', { name: 'Take1' })
    await scene.hover()
    await expect(scene).toHaveAttribute('data-highlight', '')
    await scene.click()
    await expect(page.locator('body')).toHaveAttribute('data-copied', /Scene "take1" · film frame 0/)
    await expect(slider).toHaveValue('2')
    await canvas.click({ modifiers: ['ControlOrMeta'] })
    await expect(page.locator('body')).toHaveAttribute('data-copied',
      /Film frame 48 .*Current scene "take1" · assets\/footage\/take1.mp4.*Picture point .*1280×720/s)
    await expect(page.getByRole('button', { name: 'Play' })).toBeVisible()
    await expect
      .poll(
        () =>
          readdirSync(join(project, '.edit/proxies')).filter((f) => /^[a-f0-9]+\.mp4$/.test(f))
            .length,
      )
      .toBe(1)
    const source = join(project, 'src/main.rs')
    const film = readFileSync(source, 'utf8')
    // Keep the old recording as an inset only. A title follows the layer clock
    // across the cut even when we scrub backwards through the cached pictures.
    writeFileSync(source, `use edit_film::*;
fn main() -> Result<()> { edit_film::main(film) }
fn base(f: &Frame) -> Result<()> {
    f.ctx.set_source_rgb(0.,0.,1.);
    f.ctx.paint()?;
    Ok(())
}
fn film() -> Film {
    Film::new([1280,720],[24,1])
        .asset("take","video","footage/take1.mp4")
        .scene(Scene::new("first",48).draw(base))
        .scene(Scene::new("second",48).draw(base))
        .layer(Layer::new("camera",24,48).clip(Clip::new("take",0)).rect([0,0,640,360]))
        .layer(Layer::new("title",12,72).draw(|f| {
            f.ctx.set_source_rgb(0.,1.,0.);
            f.ctx.rectangle(16.*f.frame as f64,400.,80.,100.);
            f.ctx.fill()?;
            Ok(())
        }))
}`)
    await expect(panel).toContainText('Second', { timeout: 15_000 })
    await expect(panel).toContainText('take1.mp4')
    const sample = (x: number, y: number) => canvas.evaluate((node, [x, y]) => {
      const copy = document.createElement('canvas').getContext('2d')!
      copy.drawImage(node, x, y, 1, 1, 0, 0, 1, 1)
      return Array.from(copy.getImageData(0, 0, 1, 1).data)
    }, [x, y])
    await expect.poll(async () => (await sample(20, 20))[0]).toBeGreaterThan(230)
    await expect.poll(async () => (await sample(295, 220))[1]).toBeGreaterThan(230)
    const timeline = page.getByRole('region', { name: 'Timeline' })
    const camera = timeline.locator('[data-segment="camera"]')
    await expect(camera).toContainText('take1.mp4')
    await expect(camera).toHaveAttribute('data-reference', /00:01.000 – 00:03.000.*frames \[24, 72\)/)
    await expect(timeline.locator('[data-kind="Audio"]')).toContainText('take1.mp4')
    await expect(timeline.locator('[data-kind="Graphics"]')).toContainText('Title')
    await panel.getByText('take1.mp4').hover()
    await expect(timeline.locator('.segment[data-related=true]')).toHaveCount(2)
    const picker = page.getByRole('button', { name: 'Copy reference' })
    await picker.click()
    // Empty space in the lane is neither a selection nor a seek.
    await camera.locator('..').click({ position: { x: 3, y: 10 } })
    await expect(picker).toHaveAttribute('aria-pressed', 'true')
    await camera.locator('span').click()
    await expect(page.locator('body')).toHaveAttribute('data-copied',
      /Layer "camera".*assets\/footage\/take1.mp4.*frames \[24, 72\).*Timeline.tsx/s)
    await expect(slider).toHaveValue('2')
    const bounds = (await canvas.boundingBox())!
    const point = (x: number, y: number) => ({ position: { x: x * bounds.width / 640, y: y * bounds.height / 360 } })
    await picker.click()
    await canvas.hover(point(295, 220))
    await expect(page.locator('.pick-label')).toContainText('Layer "title"')
    await expect(timeline.locator('[data-linked]')).toContainText('Title')
    await canvas.click(point(295, 220))
    await expect(page.locator('body')).toHaveAttribute('data-copied', /Layer "title".*Film frame 48/s)
    await canvas.click({ ...point(20, 20), modifiers: ['ControlOrMeta'] })
    await expect(page.locator('body')).toHaveAttribute('data-copied', /Layer "camera".*take1.mp4/)
    await canvas.click({ ...point(490, 220), modifiers: ['ControlOrMeta'] })
    await expect(page.locator('body')).toHaveAttribute('data-copied', /Edit · Scene "second"/)
    await timeline.locator('[data-segment="first"]').click({ position: { x: 3, y: 10 } })
    await expect(canvas).toHaveAttribute('data-frame', '0')
    await slider.fill('3')
    await expect(canvas).toHaveAttribute('data-frame', '72')
    expect((await sample(20, 20))[2]).toBeGreaterThan(230)
    await slider.fill('1')
    await expect(canvas).toHaveAttribute('data-frame', '24')
    expect((await sample(20, 20))[0]).toBeGreaterThan(230)
    expect((await sample(110, 220))[1]).toBeGreaterThan(230)
    await picker.click()
    await canvas.hover(point(110, 220))
    await expect(page.locator('.pick-label')).toContainText('Layer "title"')
    await canvas.hover(point(295, 220))
    await expect(page.locator('.pick-label')).toContainText('Scene "first"')
    await page.keyboard.press('Escape')
    await expect(page.locator('[data-linked], [data-highlight]')).toHaveCount(0)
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
    await expect(panel).not.toContainText('take1.mp4')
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
