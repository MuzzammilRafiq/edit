import { memo, useEffect, useMemo, useRef, useState, type PointerEvent } from 'react'
import { AudioLines, Film, Layers, Video } from 'lucide-react'
import { time, title } from './DetailsPanel'
import type { Details } from './playback'

const icons = { Scenes: Film, Video, Graphics: Layers, Audio: AudioLines }
type Kind = keyof typeof icons
interface Segment {
  id: string
  start: number
  end: number
  clip?: string
}
interface Track {
  kind: Kind
  segments: Segment[]
}

// Preserve stacking order wherever layers overlap. Disjoint clips can share a lane.
function tracks(details: Details, frames: number) {
  const layers: Track[] = []
  const audio: Track[] = []
  function place(rows: Track[], kind: Kind, segment: Segment) {
    let lane = rows.length
    for (let i = rows.length - 1; i >= 0; i--) {
      if (rows[i].segments.some(s => s.start < segment.end && s.end > segment.start)) break
      if (rows[i].kind === kind) lane = i
    }
    rows[lane] ??= { kind, segments: [] }
    rows[lane].segments.push(segment)
  }
  for (const layer of details.layers ?? []) place(layers, layer.clip ? 'Video' : 'Graphics', layer)
  for (const sound of details.sounds ?? []) place(audio, 'Audio', { ...sound, clip: sound.file })
  const scenes: Track = {
    kind: 'Scenes',
    segments: details.scenes.map((scene, i) => ({ ...scene, end: details.scenes[i + 1]?.start ?? frames })),
  }
  return [...layers.reverse(), scenes, ...audio]
}

function stamp(seconds: number) {
  return time(seconds) + '.' + String(Math.floor((seconds % 1) * 1000 + 1e-6)).padStart(3, '0')
}

const Lane = memo(function Lane({ track, fps, frames, offset, hoveredAsset }: {
  hoveredAsset?: string
  track: Track, fps: number, frames: number, offset: number
}) {
  const { kind, segments } = track
  const Icon = icons[kind]
  const type = kind === 'Scenes' ? 'Scene' : kind === 'Audio' ? 'Audio' : 'Layer'
  return <div className="lane" data-kind={kind}>
    <div className="lane-name"><Icon size={15}/>{kind}</div>
    <div className="segments">
      {segments.map(({ id, start, end, clip }, i) => {
        const label = type + ' "' + id + '"' + (clip ? ' · assets/' + clip : '')
        const range = stamp(start / fps) + ' – ' + stamp(end / fps)
        const file = clip?.split('/').pop()
        return <div className="segment" key={i} title={label + '\n' + range}
          data-reference={label + ' · ' + range + ' · film frames [' + (offset + start) + ', ' + (offset + end) + ')'}
          data-segment={kind === 'Audio' ? undefined : id} data-asset={clip} data-related={!!clip && hoveredAsset === clip}
          style={{ left: 100 * start / frames + '%', width: 100 * (end - start) / frames + '%' }}>
          <strong>{title(id)}</strong>
          {file && <span>{file}</span>}
        </div>
      })}
    </div>
  </div>
})

function Ruler({ duration }: { duration: number }) {
  const ref = useRef<HTMLDivElement>(null)
  const [width, setWidth] = useState(800)
  useEffect(() => {
    const observer = new ResizeObserver(([entry]) => setWidth(entry.contentRect.width))
    observer.observe(ref.current!)
    return () => observer.disconnect()
  }, [])
  const step = [.1, .2, .5, 1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 1800, 3600]
    .find(t => width * t / duration >= 78) ?? Math.ceil(duration / 8)
  return <div className="ticks" ref={ref} aria-hidden="true"
    style={{ backgroundSize: 100 * step / duration / 5 + '% 4px' }}>
    {Array.from({ length: Math.ceil(duration / step) }, (_, i) =>
      <span key={i} style={{ left: 100 * i * step / duration + '%' }}>
        {step < 1 ? (i * step).toFixed(1) + 's' : time(i * step)}
      </span>)}
  </div>
}

export function Timeline({ details, duration, position, seek, hoveredAsset }: {
  hoveredAsset?: string
  details: Details, duration: number, position: number, seek: (seconds: number) => void
}) {
  const fps = details.rate[0] / details.rate[1]
  const frames = details.frames || Math.round(duration * fps)
  const rows = useMemo(() => tracks(details, frames), [details, frames])
  const ruler = useRef<HTMLInputElement>(null)
  const scroll = useRef<HTMLElement>(null)
  const fraction = Math.min(position * fps / frames, 1)
  useEffect(() => {
    const view = scroll.current!
    const track = ruler.current!
    const x = track.offsetWidth * fraction
    const visible = view.clientWidth - (view.scrollWidth - track.offsetWidth)
    if (x < view.scrollLeft || x > view.scrollLeft + visible)
      view.scrollLeft = x - visible * .25
  }, [fraction])

  function scrub(event: PointerEvent<HTMLDivElement>) {
    if (event.pointerType === 'touch' || event.defaultPrevented || event.button !== 0 || event.metaKey || event.ctrlKey) return
    if (!(event.target as Element).closest('.segments')) return
    event.currentTarget.setPointerCapture(event.pointerId)
    move(event)
  }
  function move(event: PointerEvent<HTMLDivElement>) {
    if (!event.currentTarget.hasPointerCapture(event.pointerId)) return
    seekAt(event.clientX)
  }

  function seekAt(x: number) {
    const rect = ruler.current!.getBoundingClientRect()
    const frame = Math.floor((x - rect.left) * frames / rect.width)
    seek(Math.max(0, Math.min(duration, frame / fps)))
  }

  return <section className="timeline" aria-label="Timeline" ref={scroll}>
    <div className="tracks" onPointerDown={scrub} onPointerMove={move}
      onClick={event => {
        if (event.nativeEvent instanceof PointerEvent && event.nativeEvent.pointerType === 'touch'
          && (event.target as Element).closest('.segments')) seekAt(event.clientX)
      }}
      style={{ minWidth: Math.min(6000, Math.max(480, 116 + details.scenes.length * 136)) }}>
      <div className="ruler">
        <div className="lane-name">Timeline</div>
        <div className="scale">
          <Ruler duration={frames / fps}/>
          <input ref={ruler} aria-label="Playback position" type="range" min={0} max={duration} step="any"
            value={position} aria-valuetext={stamp(position)} onChange={e => seek(e.target.valueAsNumber)}/>
          <i style={{ left: 100 * fraction + '%' }}/>
        </div>
      </div>
      {rows.map((track, i) =>
        <Lane key={i} track={track} hoveredAsset={hoveredAsset} frames={frames} fps={fps} offset={details.startFrame ?? 0}/>)}
      <div className="playhead"><i style={{ left: 100 * fraction + '%' }}/></div>
    </div>
  </section>
}
