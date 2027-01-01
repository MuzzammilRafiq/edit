import { useEffect, useRef, useState } from 'react'
import { Pause, Play } from 'lucide-react'

function time(seconds: number) {
  const pad = (n: number) => String(Math.floor(n)).padStart(2, '0')
  return pad(seconds / 60) + ':' + pad(seconds % 60)
}

export function Preview({ name }: { name: string }) {
  const player = useRef<HTMLVideoElement>(null)
  const [active, setActive] = useState<string>()
  const [portrait, setPortrait] = useState(false)
  const [playing, setPlaying] = useState(false)
  const [position, setPosition] = useState(0)
  const [duration, setDuration] = useState(0)
  const [failed, setFailed] = useState<string>()

  function toggle() {
    const video = player.current
    if (!video) return
    if (video.paused) void video.play().catch(() => {
      if (player.current === video) setFailed(video.dataset.name)
    })
    else video.pause()
  }

  // Keep the previous player mounted until the replacement decodes a picture.
  function ready(video: HTMLVideoElement, file: string) {
    if (file !== name || file === active) return
    if (!video.videoWidth || !Number.isFinite(video.duration) || !video.duration) {
      setFailed(file)
      return
    }
    const old = player.current
    old?.pause()
    const at = old && !old.ended && old.currentTime < video.duration ? old.currentTime : 0
    if (at) video.currentTime = at
    setPortrait(video.videoHeight > video.videoWidth)
    setPosition(at)
    setDuration(video.duration)
    setPlaying(false)
    setFailed(undefined)
    setActive(file)
  }

  const files = active && active !== name ? [active, name] : [name]
  return <>
    <div className="screen" data-portrait={portrait}>
      {files.map(file => <video key={file} data-name={file}
        ref={file === active ? player : undefined}
        aria-label="Preview" hidden={file !== active} src={'/api/media/' + encodeURIComponent(file)}
        preload="auto" playsInline disablePictureInPicture onClick={toggle}
        onLoadedData={event => ready(event.currentTarget, file)}
        onTimeUpdate={event => { if (file === active) setPosition(event.currentTarget.currentTime) }}
        onPlay={() => setPlaying(true)} onPause={() => setPlaying(false)}
        onError={() => setFailed(file)} />)}
      {!active && <span>{failed === name ? 'Preview unavailable' : 'Loading preview…'}</span>}
    </div>
    {active && <Transport playing={playing} position={position} duration={duration} toggle={toggle}
      seek={seconds => {
        if (player.current) player.current.currentTime = seconds
        setPosition(seconds)
      }}/>}
    {failed === name && <p role="alert">
      {active && active !== name ? 'The new render could not play. Showing the previous preview.' : 'This render could not play.'}
    </p>}
  </>
}

export function Transport({ playing, position, duration, toggle, seek }: {
  playing: boolean, position: number, duration: number, toggle: () => void, seek: (time: number) => void
}) {
  useEffect(() => {
    function shortcut(event: KeyboardEvent) {
      if (event.code !== 'Space' || event.target instanceof HTMLButtonElement) return
      event.preventDefault()
      if (!event.repeat) toggle()
    }
    window.addEventListener('keydown', shortcut)
    return () => window.removeEventListener('keydown', shortcut)
  }, [toggle])

  return <div className="transport">
      <button aria-label={playing ? 'Pause' : 'Play'} title="Space" onClick={toggle}>
        {playing ? <Pause size={17} fill="currentColor"/> : <Play size={17} fill="currentColor"/>}
      </button>
      <time>{time(position)}</time>
      <input aria-label="Playback position" type="range" min={0} max={duration} step="any"
        value={position} aria-valuetext={time(position)}
        style={{backgroundSize: (100 * position / duration) + '% 3px, 100% 3px'}}
        onChange={event => seek(event.target.valueAsNumber)}/>
      <time>{time(duration)}</time>
    </div>
}
