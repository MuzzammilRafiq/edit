import type { Film } from '../../engine/project.ts'
import { approach } from './scenes/approach.ts'
import { totality } from './scenes/totality.ts'

export default {
  size: [1920, 1080],
  rate: [24, 1],
  assets: {
    Inter: { kind: 'font', file: 'fonts/inter.woff2' },
  },
  scenes: [
    { id: 'approach', frames: 72, draw: approach },
    { id: 'totality', frames: 72, draw: totality },
  ],
} satisfies Film
