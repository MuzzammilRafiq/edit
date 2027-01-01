import type { Frame } from '../../../engine/project.ts'

export function titles(
  { ctx: c, globalSeconds: t, bezier }: Frame,
  title: number,
  caption: number,
) {
  const arrival = Array.from('UMBRA', (_, i) => bezier((t - 0.12 * i) / 1.25, 0.16, 1, 0.3, 1))
  c.textAlign = 'center'
  c.textBaseline = 'middle'
  c.fillStyle = '#fff8eb'
  c.font = '500 128px Georgia, serif'
  c.shadowColor = '#090713'
  c.shadowBlur = c.canvas.width / 135
  Array.from('UMBRA').forEach((letter, i) => {
    const u = arrival[i]
    c.globalAlpha = (0.92 + 0.08 * u) * title
    c.fillText(letter, 960 + (i - 2) * (194 + 5 * t), 520 + 22 * (1 - u))
  })
  c.shadowBlur = 0
  c.globalAlpha = caption
  c.font = '19px Inter'
  c.fillStyle = '#ffc595'
  c.fillText('A   S T U D Y   O F   L I G H T', 960, 928)
  c.globalAlpha = 1
}
