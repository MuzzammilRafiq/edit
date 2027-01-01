import { useRef, useState } from 'react'
import type { Details } from './playback'
import { Player } from './Player'

export interface Render {
  name: string
  details?: Details
}

export function Preview({ render }: { render: Render }) {
  const player = useRef<HTMLVideoElement>(null)
  const [active, setActive] = useState<Render>()
  const [size, setSize] = useState<[number, number]>()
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

  // Keep the previous player and its details until the replacement decodes a picture.
  function ready(video: HTMLVideoElement, file: string) {
    if (file !== render.name || file === active?.name) return
    if (!video.videoWidth || !Number.isFinite(video.duration) || !video.duration) {
      setFailed(file)
      return
    }
    const old = player.current
    old?.pause()
    const at = old && !old.ended && old.currentTime < video.duration ? old.currentTime : 0
    if (at) video.currentTime = at
    setPosition(at)
    setSize([video.videoWidth, video.videoHeight])
    setDuration(video.duration)
    setPlaying(false)
    setFailed(undefined)
    setActive(render)
  }

  const replacing = active && active.name !== render.name
  const files = replacing ? [active.name, render.name] : [render.name]
  const current = replacing ? active : render
  const error = failed === render.name
    ? replacing ? 'The new render could not play. Showing the previous preview.' : 'This render could not play.'
    : undefined
  return <Player file={current.name} details={current.details} playing={playing} error={error}
    size={size}
    position={position} duration={duration} toggle={toggle}
    seek={seconds => {
      if (player.current) player.current.currentTime = seconds
      setPosition(seconds)
    }}>
    {files.map(file => <video key={file} data-name={file}
      ref={file === active?.name ? player : undefined}
      aria-label="Preview" hidden={file !== active?.name} src={'/api/media/' + encodeURIComponent(file)}
      preload="auto" playsInline disablePictureInPicture onClick={toggle}
      onLoadedData={event => ready(event.currentTarget, file)}
      onTimeUpdate={event => { if (file === active?.name) setPosition(event.currentTarget.currentTime) }}
      onPlay={() => setPlaying(true)} onPause={() => setPlaying(false)}
      onError={() => setFailed(file)} />)}
    {!active && <span>{error ? 'Preview unavailable' : 'Loading preview…'}</span>}
  </Player>
}
