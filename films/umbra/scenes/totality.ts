import type { Draw } from '../../../engine/project.ts'
import { eclipse } from '../shared/eclipse.ts'
import { titles } from '../shared/titles.ts'

export const totality: Draw = (frame) => {
  eclipse(frame)
  const title = 1 - frame.ease(2.1, 0.9)
  const caption = 1 - frame.ease(1.9, 0.9)
  titles(frame, title, caption)
}
