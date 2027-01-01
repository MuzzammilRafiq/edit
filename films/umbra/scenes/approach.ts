import type { Draw } from '../../../engine/project.ts'
import { eclipse } from '../shared/eclipse.ts'
import { titles } from '../shared/titles.ts'

export const approach: Draw = (frame) => {
  eclipse(frame)
  titles(frame, 1, frame.ease(0.55, 1.3))
}
