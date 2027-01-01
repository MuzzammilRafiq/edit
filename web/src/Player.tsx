import { useEffect, useRef, useState, type CSSProperties, type ReactNode } from 'react'
import { Maximize, Minimize, PanelRight, Pause, Play, StepBack, StepForward } from 'lucide-react'
import { DetailsPanel, time, title } from './DetailsPanel'
import { ReferencePicker } from './ReferencePicker'
import { Timeline } from './Timeline'
import type { Status } from './playback'

export function Header({ title, children }: { title: string, children?: ReactNode }) {
  return <header>
    <title>{title + ' — Edit'}</title>
    <div className="brand"><img src="/mark.svg" alt="" width="26" height="24"/>Edit</div>
    <span className="project" title={title}>{title}</span>
    {children}
  </header>
}

interface Props extends Status {
  children: ReactNode
  file?: string
  size?: [number, number]
  toggle: () => void
  seek: (time: number) => void
}

export function Player({ file, size, children, playing, position, duration, details, hits, error, toggle, seek }: Props) {
  const viewer = useRef<HTMLElement>(null)
  const [hoveredAsset, setHoveredAsset] = useState<string>()
  const [expanded, setExpanded] = useState(true)
  const [full, setFull] = useState(false)
  const [idle, setIdle] = useState(false)
  const dimensions = details?.size ?? size
  const fps = details && details.rate[0] / details.rate[1]
  const name = details ? title(details.name) : file ?? 'Preview'
  const panel = !!details && expanded

  async function fullscreen() {
    if (document.fullscreenElement) await document.exitFullscreen()
    else if (full) setFull(false)
    else {
      try {
        await viewer.current!.requestFullscreen()
      } catch {
        // Some mobile browsers and embedded views only allow a viewport-sized player.
        setFull(true)
      }
    }
  }

  useEffect(() => {
    const sync = () => setFull(document.fullscreenElement === viewer.current)
    // Space should still play after a pointer click. Keep keyboard focus for Tab users.
    function releasePointerFocus(event: MouseEvent) {
      if (event.detail && event.target instanceof Element) event.target.closest('button')?.blur()
    }
    document.addEventListener('click', releasePointerFocus)
    document.addEventListener('fullscreenchange', sync)
    return () => {
      document.removeEventListener('click', releasePointerFocus)
      document.removeEventListener('fullscreenchange', sync)
    }
  }, [])

  useEffect(() => {
    if (!full || !playing) return
    let timer: number
    function wake() {
      setIdle(false)
      clearTimeout(timer)
      timer = window.setTimeout(() => setIdle(true), 2200)
    }
    wake()
    window.addEventListener('pointermove', wake)
    window.addEventListener('keydown', wake)
    return () => {
      clearTimeout(timer)
      window.removeEventListener('pointermove', wake)
      window.removeEventListener('keydown', wake)
    }
  }, [full, playing])

  function step(direction: number) {
    if (!fps) return
    if (playing) toggle()
    const frame = Math.floor(position * fps + 1e-7) + direction
    seek(Math.min(duration, Math.max(0, frame / fps)))
  }

  useEffect(() => {
    if (!duration) {
      if (full) void fullscreen()
      return
    }
    function shortcut(event: KeyboardEvent) {
      if (event.altKey || event.ctrlKey || event.metaKey) return
      if (event.code === 'Space' && !(event.target instanceof HTMLButtonElement)) {
        event.preventDefault()
        if (!event.repeat) toggle()
      } else if (event.code === 'KeyF' && !event.repeat) void fullscreen()
      else if (event.key === 'Escape' && full && !document.fullscreenElement) setFull(false)
      else if (fps && (event.key === 'ArrowLeft' || event.key === 'ArrowRight')) {
        event.preventDefault()
        step(event.key === 'ArrowLeft' ? -1 : 1)
      }
    }
    window.addEventListener('keydown', shortcut)
    return () => window.removeEventListener('keydown', shortcut)
  })

  const fullLabel = full ? 'Exit fullscreen' : 'Enter fullscreen'
  const panelLabel = expanded ? 'Hide project details' : 'Show project details'
  const playLabel = playing ? 'Pause' : 'Play'
  return <>
    <Header title={name}>
      {duration > 0 && <span className="status" data-live={!file && !error}>
        {file ? 'Rendered preview' : error ? 'Last preview' : 'Live preview'}
      </span>}
      {!full && <ReferencePicker file={file} details={details} hits={hits} pause={playing ? toggle : undefined}/>}
      {details && <button className="sidebar-toggle" aria-label={panelLabel} title={panelLabel}
        aria-expanded={panel} onClick={() => setExpanded(!expanded)}><PanelRight size={18}/></button>}
    </Header>
    <main data-panel={panel}
      onPointerOver={e => setHoveredAsset((e.target as Element).closest<HTMLElement>('[data-asset]')?.dataset.asset)}
      onPointerLeave={() => setHoveredAsset(undefined)}>
      <section ref={viewer} className="viewer" aria-label="Video preview"
        data-full={full} data-idle={full && playing && idle}>
        <div className="stage">
          <div className="screen" data-portrait={!!dimensions && dimensions[1] > dimensions[0]}
            style={{ '--ratio': dimensions ? dimensions[0] / dimensions[1] : 16 / 9 } as CSSProperties}>
            {children}
          </div>
        </div>
        {duration > 0 && <div className="transport">
          {(full || !details) && <div className="scrubber">
            <input aria-label="Playback position" type="range" min={0} max={duration} step="any"
              value={position} aria-valuetext={time(position)}
              style={{backgroundSize: (100 * position / duration) + '% 4px, 100% 4px'}}
              onChange={event => seek(event.target.valueAsNumber)}/>
            {details && fps && details.scenes.slice(1).map(scene =>
              <i key={scene.id} style={{left: (100 * scene.start / fps / duration) + '%'}}/>)}
          </div>}
          <div className="timing"><time>{time(position)}</time><span>/</span><time>{time(duration)}</time></div>
          <div className="controls">
            {fps && <button aria-label="Previous frame" title="Previous frame (←)" onClick={() => step(-1)}>
              <StepBack size={18} fill="currentColor"/>
            </button>}
            <button className="play" aria-label={playLabel} title={playLabel + ' (Space)'} onClick={toggle}>
              {playing ? <Pause size={19} fill="currentColor"/> : <Play size={19} fill="currentColor"/>}
            </button>
            {fps && <button aria-label="Next frame" title="Next frame (→)" onClick={() => step(1)}>
              <StepForward size={18} fill="currentColor"/>
            </button>}
          </div>
          <div className="view-controls">
            {full && <ReferencePicker file={file} details={details} hits={hits} pause={playing ? toggle : undefined}/>}
            <button className="fullscreen" aria-label={fullLabel} title={fullLabel + ' (F)'} onClick={fullscreen}>
              {full ? <Minimize size={20}/> : <Maximize size={20}/>}
            </button>
          </div>
        </div>}
        {error && <p role="alert">{error}</p>}
      </section>
      {!full && details && duration > 0 &&
        <Timeline hoveredAsset={hoveredAsset} details={details} duration={duration} position={position} seek={seek}/>}
      {panel && <DetailsPanel hoveredAsset={hoveredAsset} details={details} position={position} seek={seek}/>}
    </main>
  </>
}
