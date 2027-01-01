import type { Frame } from '../../../engine/project.ts'

type ColorStop = [number, string]

function radialGlow(
  c: CanvasRenderingContext2D,
  x: number,
  y: number,
  r: number,
  stops: ColorStop[],
) {
  const g = c.createRadialGradient(x, y, 0, x, y, r)
  for (const [at, color] of stops) g.addColorStop(at, color)
  c.fillStyle = g
  c.fillRect(x - r, y - r, r * 2, r * 2)
}

function drawBackgroundAndCorona(c: CanvasRenderingContext2D, t: number) {
  let seed = 42
  function random() {
    seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0
    return seed / 4294967296
  }

  radialGlow(c, -340, -190, 1050, [
    [0, '#1f344c'],
    [1, '#10183100'],
  ])
  for (let i = 0; i < 1700; i++) {
    const x = random() * 2000 - 1000,
      y = random() * 1160 - 580
    const size = 0.55 + 2.2 * random() ** 6
    c.fillStyle = 'rgba(207,223,255,' + (0.14 + 0.62 * random()) + ')'
    c.fillRect(x + t * size, y, size, size)
  }

  const phase = (t - 3.7) * 0.29
  const sunX = Math.sin(phase) * 35,
    sunY = 1.8 - 16 * Math.sin(phase)
  c.save()
  c.translate(sunX, sunY)
  radialGlow(c, 0, 0, 920, [
    [0, '#ffeaad'],
    [0.34, '#ffc266'],
    [0.39, '#ff9340ba'],
    [0.5, '#f6712c56'],
    [0.74, '#ed582022'],
    [1, '#fe602000'],
  ])
  // Wisps of the corona follow fixed polar directions at every sample.
  c.globalCompositeOperation = 'lighter'
  for (let i = 0; i < 3700; i++) {
    const a = random() * Math.PI * 2,
      x = Math.cos(a),
      y = Math.sin(a)
    const reach = 310 + random() ** 3 * (125 + 125 * x * x + 34 * Math.sin(18 * a + t))
    c.strokeStyle = 'rgba(255,172,96,.038)'
    c.lineWidth = 1 + random() * 3.2
    c.beginPath()
    c.moveTo(x * 278, y * 278)
    c.quadraticCurveTo(x * 326, y * 326, x * reach + y * 12, y * reach - x * 12)
    c.stroke()
  }
  c.globalCompositeOperation = 'source-over'
  radialGlow(c, 0, 0, 368, [
    [0, '#ffffea'],
    [0.79, '#fffed8'],
    [0.825, '#ffe7b0'],
    [0.86, '#ffa74daa'],
    [1, '#fa7a2600'],
  ])
  c.restore()

  const disc = c.createLinearGradient(-250, -270, 240, 270)
  disc.addColorStop(0, '#0b0d17')
  disc.addColorStop(1, '#010209')
  c.fillStyle = disc
  c.beginPath()
  c.arc(0, 0, 287, 0, Math.PI * 2)
  c.fill()
}

// Decoupled orbiting rim glare so its color, size, and timing can change independently
// from the background starfield and eclipse corona.
function drawRimGlare(
  c: CanvasRenderingContext2D,
  t: number,
  globalEase: Frame['globalEase'],
) {
  const angle = 2.65 - globalEase(2.8, 1.8) * 3.05
  const flare = Math.exp(-Math.pow((t - 3.6) / 0.44, 2))
  const fx = 286 * Math.cos(angle),
    fy = 286 * Math.sin(angle)
  const radius = 82 + 165 * flare

  // Soft source-over blue halo keeps the glare clearly blue even over the warm corona rim.
  c.globalCompositeOperation = 'source-over'
  radialGlow(c, fx, fy, radius * 1.08, [
    [0, '#a8e4ffdd'],
    [0.24, '#2f9bffc2'],
    [0.52, '#1560eb66'],
    [0.78, '#0c38b824'],
    [1, '#0a2b9900'],
  ])

  // Additive bright ice-white specular core on top.
  c.globalCompositeOperation = 'lighter'
  radialGlow(c, fx, fy, radius * 0.65, [
    [0, '#ffffff'],
    [0.16, '#c4eeff'],
    [0.45, '#3aa8ff80'],
    [1, '#1c6cff00'],
  ])
  c.globalCompositeOperation = 'source-over'
}

// The orbit and star field use absolute film time so the cut never resets them.
export function eclipse({ ctx: c, globalSeconds: t, globalEase }: Frame) {
  c.fillStyle = '#070b16'
  c.fillRect(0, 0, 1920, 1080)
  c.save()
  c.translate(960, 518)
  c.scale(1 + t * 0.014, 1 + t * 0.014)
  drawBackgroundAndCorona(c, t)
  drawRimGlare(c, t, globalEase)
  c.restore()
}
