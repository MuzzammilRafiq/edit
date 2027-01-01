import { useEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { Check, MousePointerSquareDashed, X } from 'lucide-react'
import type { Details, Hit, Layer, Rect } from './playback'

interface Context {
  details?: Details
  hits?: Hit[]
  file?: string
  pause?: () => void
}

type Media = HTMLVideoElement | HTMLCanvasElement
interface Target {
  node: Element
  label: string
  box?: Rect
  point?: { coordinates: string, description: string }
  segment?: string
}

// Only meaningful controls and content are targets. An icon belongs to its
// button, a value to its property, and a filename to its entire asset row.
function targetOf(node: Element | null) {
  if (!node?.closest('#root') || node.closest('.picker, .copy-notice')) return
  return node.closest(
    'button, input, canvas[data-frame], video:not([hidden]), [data-reference], dl div, h1, h2, p, .timing, .brand, .project, .status, .screen span, .lane-name',
  )
}

function selector(node: Element): string {
  if (node.id) return '#' + CSS.escape(node.id)
  const parent = node.parentElement
  if (!parent) return node.localName
  let part = node.localName
  if (node.classList.length) part += '.' + CSS.escape(node.classList[0])
  const siblings = Array.from(parent.children).filter(child => child.localName === node.localName)
  if (siblings.length > 1) part += ':nth-of-type(' + (siblings.indexOf(node) + 1) + ')'
  return selector(parent) + ' > ' + part
}

function frameOf(media: Media, details: Details) {
  const fps = details.rate[0] / details.rate[1]
  const frame = media instanceof HTMLCanvasElement ? Number(media.dataset.frame)
    : Math.min(Math.floor(media.currentTime * fps + 1e-6), (details.frames ?? Infinity) - 1)
  const scene = details.scenes.find((s, i, all) => s.start <= frame && (!all[i + 1] || all[i + 1].start > frame))
  return { fps, frame, scene }
}

function contain([left, top, w, h]: Rect, [width, height]: number[]): Rect {
  const scale = Math.min(w / width, h / height)
  return [left + (w - width * scale) / 2, top + (h - height * scale) / 2, width * scale, height * scale]
}

function layerAt(layers: Layer[], hits: Hit[] | undefined, frame: number, x: number, y: number,
  size: [number, number], pixels: [number, number]) {
  for (let i = layers.length - 1; i >= 0; i--) {
    const layer = layers[i]
    if (frame < layer.start || frame >= layer.end) continue
    if (hits) {
      const hit = hits.find(h => h.id === layer.id)
      const px = Math.floor(x * pixels[0]), py = Math.floor(y * pixels[1])
      if (hit?.runs.some(([row, left, right]) => py >= row && py < row + 4 && px >= left && px < right))
        return { layer, rect: hit.bounds, size: pixels }
    } else {
      // File previews have placement metadata but no per-pixel drawing masks.
      if (!layer.clip && !layer.rect) continue
      const area: Rect = layer.rect ?? [0, 0, ...size]
      const rect = layer.contain ? contain(area, layer.contain) : area
      const [l, t, w, h] = rect
      if (x * size[0] >= l && x * size[0] < l + w && y * size[1] >= t && y * size[1] < t + h)
        return { layer, rect, size }
    }
  }
}

function resolve(node: Element, event: MouseEvent, { details, hits }: Context): Target | undefined {
  if (!(node instanceof HTMLVideoElement || node instanceof HTMLCanvasElement)) {
    const label = node.getAttribute('data-reference') ?? node.getAttribute('aria-label')
      ?? (node as HTMLElement).innerText.trim().replace(/\s+/g, ' ').slice(0, 240)
    return { node, label }
  }
  const pixels: [number, number] = node instanceof HTMLVideoElement
    ? [node.videoWidth, node.videoHeight] : [node.width, node.height]
  if (!pixels[0] || !pixels[1]) return
  const rect = node.getBoundingClientRect()
  const [left, top, w, h] = contain([rect.left, rect.top, rect.width, rect.height], pixels)
  const x = (event.clientX - left) / w, y = (event.clientY - top) / h
  if (x < 0 || y < 0 || x >= 1 || y >= 1) return
  const [width, height] = details?.size ?? pixels
  const coordinates = `(${Math.floor(x * width)}, ${Math.floor(y * height)})`
  const point = {
    coordinates,
    description: `Picture point ${coordinates} from top left of ${width}×${height} (${(x * 100).toFixed(1)}%, ${(y * 100).toFixed(1)}%)`,
  }
  if (details) {
    const { frame, scene } = frameOf(node, details)
    const hit = layerAt(details.layers ?? [], hits, frame, x, y, details.size, pixels)
    if (hit) {
      const { layer, rect: [l, t, rw, rh], size: [sw, sh] } = hit
      const box: Rect = [left + l / sw * w, top + t / sh * h, rw / sw * w, rh / sh * h]
      const label = 'Layer "' + layer.id + '"' + (layer.clip ? ' · assets/' + layer.clip : '')
      return { node, label, point, box, segment: layer.id }
    }
    if (scene) return { node, label: 'Scene "' + scene.id + '"', point, segment: scene.id }
  }
  return { node, label: 'Picture', point }
}

function describe({ node, label, point }: Target, event: MouseEvent, { details, file }: Context) {
  const source = node.closest('aside') ? 'DetailsPanel'
    : node.closest('.timeline') ? 'Timeline'
    : node.closest('.screen') ? (file ? 'Preview' : 'Live')
    : node.closest('header, .viewer') ? 'Player' : 'main'
  const rect = node.getBoundingClientRect()
  const lines = [
    `Edit · ${label}`,
    `web/src/${source}.tsx · ${selector(node)}`,
    `Viewport ${innerWidth}×${innerHeight} · element ${Math.round(rect.width)}×${Math.round(rect.height)} at (${Math.round(rect.x)}, ${Math.round(rect.y)})`,
  ]
  if (event.detail) lines.push(`Click (${event.clientX}, ${event.clientY}) in viewport`)
  if (details) lines.push('Film ' + details.name)
  if (file) lines.push('Render ' + file)
  const media = document.querySelector<Media>('video:not([hidden]), canvas[data-frame]')
  if (media instanceof HTMLVideoElement) lines.push(`Playback ${media.currentTime.toFixed(3)}s`)
  if (media && details) {
    const { frame, scene, fps } = frameOf(media, details)
    const absolute = (details.startFrame ?? 0) + frame
    lines.push(`Film frame ${absolute} (${(absolute / fps).toFixed(3)}s)`)
    if (scene) lines.push(`Current scene "${scene.id}"` + (scene.clip ? ' · assets/' + scene.clip : ''))
  }
  if (point) lines.push(point.description)
  return lines.join('\n')
}

export function ReferencePicker({ details, file, hits, pause }: Context) {
  const [picking, setPicking] = useState(false)
  const [copied, setCopied] = useState(false)
  const [manual, setManual] = useState('')
  const pointer = useRef<MouseEvent | null>(null)
  const outline = useRef<HTMLDivElement>(null)
  const tooltip = useRef<HTMLDivElement>(null)

  useEffect(() => {
    if (!copied) return
    const timer = setTimeout(() => setCopied(false), 2200)
    return () => clearTimeout(timer)
  }, [copied])

  useEffect(() => {
    const context = { details, file, hits }
    let highlighted: Element | undefined
    let linked: Element | null = null
    function clear() {
      if (!highlighted && !linked && tooltip.current?.hidden) return
      highlighted?.removeAttribute('data-highlight')
      linked?.removeAttribute('data-linked')
      linked = null
      highlighted = undefined
      if (outline.current) outline.current.hidden = true
      if (tooltip.current) tooltip.current.hidden = true
    }
    function show(event: MouseEvent, active: boolean) {
      const node = targetOf(document.elementFromPoint(event.clientX, event.clientY))
      const target = node && active && !manual ? resolve(node, event, context) : undefined
      clear()
      const tip = tooltip.current, box = outline.current
      if (!target || !tip || !box) return
      if (target.box) {
        const [left, top, width, height] = target.box
        Object.assign(box.style, { left: left + 'px', top: top + 'px', width: width + 'px', height: height + 'px' })
        box.hidden = false
      } else if (!target.point) {
        highlighted = target.node
        highlighted.setAttribute('data-highlight', '')
      }
      if (target.segment) {
        linked = document.querySelector('[data-segment="' + CSS.escape(target.segment) + '"]')
        linked?.setAttribute('data-linked', '')
      }
      tip.textContent = target.label + (target.point ? ' · ' + target.point.coordinates : '')
      tip.hidden = false
      const x = target.box?.[0] ?? event.clientX + 14
      const y = target.box?.[1] ?? event.clientY
      tip.style.left = Math.max(6, Math.min(x, innerWidth - tip.offsetWidth - 6)) + 'px'
      tip.style.top = (y < 46 ? event.clientY + 18 : y - 36) + 'px'
    }
    function hover(event: PointerEvent) {
      pointer.current = event
      if (picking || event.metaKey || event.ctrlKey) show(event, true)
      else clear()
    }
    function refresh() {
      if (pointer.current) show(pointer.current, picking || pointer.current.metaKey || pointer.current.ctrlKey)
    }
    function leave() {
      pointer.current = null
      clear()
    }
    function pickingClick(event: MouseEvent) {
      return !manual && event.button === 0 && (picking || event.metaKey || event.ctrlKey)
    }
    function down(event: MouseEvent) {
      if (pickingClick(event) && event.target instanceof Element && !event.target.closest('.picker')) {
        event.preventDefault()
        event.stopPropagation()
      }
    }
    async function copy(event: MouseEvent) {
      if (!pickingClick(event) || !(event.target instanceof Element) || event.target.closest('.picker')) return
      event.preventDefault()
      event.stopPropagation()
      const node = targetOf(event.target)
      const target = node && resolve(node, event, context)
      if (!target) return
      const text = describe(target, event, context)
      leave()
      setPicking(false)
      setCopied(false)
      try {
        await navigator.clipboard.writeText(text)
        setCopied(true)
      } catch {
        setManual(text)
      }
    }
    function key(event: KeyboardEvent) {
      if (manual && event.target instanceof Element && event.target.closest('.copy-notice')) event.stopPropagation()
      if (event.key === 'Escape' && (manual || picking)) {
        event.stopPropagation()
        leave()
        setPicking(false)
        setManual('')
      }
      if ((event.key === 'Control' || event.key === 'Meta') && pointer.current)
        show(pointer.current, picking || event.metaKey || event.ctrlKey)
    }
    refresh()
    document.addEventListener('pointermove', hover)
    document.addEventListener('pointerleave', leave)
    document.addEventListener('scroll', refresh, true)
    window.addEventListener('blur', leave)
    window.addEventListener('resize', refresh)
    document.addEventListener('pointerdown', down, true)
    document.addEventListener('mousedown', down, true)
    document.addEventListener('click', copy, true)
    document.addEventListener('keydown', key, true)
    document.addEventListener('keyup', key, true)
    return () => {
      clear()
      document.removeEventListener('pointermove', hover)
      document.removeEventListener('pointerleave', leave)
      document.removeEventListener('scroll', refresh, true)
      window.removeEventListener('blur', leave)
      window.removeEventListener('resize', refresh)
      document.removeEventListener('pointerdown', down, true)
      document.removeEventListener('mousedown', down, true)
      document.removeEventListener('click', copy, true)
      document.removeEventListener('keydown', key, true)
      document.removeEventListener('keyup', key, true)
    }
  }, [picking, manual, details, file, hits])

  return <>
    <button className="picker" aria-label="Copy reference" aria-pressed={picking}
      title="Pick an element to copy for your agent (⌘/Ctrl + click)"
      onClick={() => { if (!picking) pause?.(); setManual(''); setCopied(false); setPicking(!picking) }}>
      <MousePointerSquareDashed size={17}/><span>{picking ? 'Cancel · Esc' : 'Copy reference'}</span>
    </button>
    {createPortal(<>
      <div ref={outline} className="pick-box" hidden/>
      <div ref={tooltip} className="pick-label" aria-hidden="true" hidden/>
      {(copied || manual) && <div className="copy-notice" role="status">
        {manual ? <>
          <div>Copy this reference manually<button aria-label="Dismiss" onClick={() => setManual('')}><X size={16}/></button></div>
          <textarea aria-label="Element reference" readOnly autoFocus onFocus={e => e.target.select()} value={manual}/>
        </> : <><Check size={16}/>Reference copied</>}
      </div>}
    </>, document.fullscreenElement ?? document.body)}
  </>
}
