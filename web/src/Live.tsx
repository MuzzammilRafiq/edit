import { useEffect, useRef, useState } from 'react'
import { playback, type Status } from './playback'
import { Player } from './Player'

export function Live() {
  const canvas = useRef<HTMLCanvasElement>(null)
  const player = useRef<ReturnType<typeof playback> | null>(null)
  const [state, setState] = useState<Status>({ playing: false, position: 0, duration: 0 })
  useEffect(() => {
    const session = playback(canvas.current!, setState)
    player.current = session
    return () => session.dispose()
  }, [])
  const toggle = () => player.current?.toggle()
  return <Player {...state} toggle={toggle} seek={t => player.current?.seek(t)}>
    <canvas ref={canvas} aria-label="Preview" onClick={toggle}/>
    {!state.duration && <span>{state.error ? 'Waiting for the film' : 'Preparing live preview…'}</span>}
  </Player>
}
