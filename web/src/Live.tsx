import { useEffect, useRef, useState } from 'react'
import { playback, type Status } from './playback'
import { Transport } from './Preview'

export function Live() {
  const canvas = useRef<HTMLCanvasElement>(null)
  const player = useRef<ReturnType<typeof playback> | null>(null)
  const [state, setState] = useState<Status>({
    playing: false,
    position: 0,
    duration: 0,
    portrait: false,
  })
  useEffect(() => {
    const session = playback(canvas.current!, setState)
    player.current = session
    return () => session.dispose()
  }, [])
  const toggle = () => player.current?.toggle()
  return (
    <>
      <div className="screen" data-portrait={state.portrait}>
        <canvas ref={canvas} aria-label="Preview" onClick={toggle} />
        {!state.duration && (
          <span>{state.error ? 'Waiting for the film' : 'Preparing live preview…'}</span>
        )}
      </div>
      {state.duration > 0 && (
        <Transport {...state} toggle={toggle} seek={(t) => player.current?.seek(t)} />
      )}
      {state.error && <p role="alert">{state.error}</p>}
    </>
  )
}
