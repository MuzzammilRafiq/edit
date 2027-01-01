import { StrictMode, useEffect, useState } from 'react'
import { createRoot } from 'react-dom/client'
import '@fontsource-variable/inter'
import './style.css'
import { Live } from './Live'
import { Preview } from './Preview'

function Monitor() {
  const [live, setLive] = useState(false)
  const [latest, setLatest] = useState<string | null>(null)
  const [offline, setOffline] = useState(false)

  useEffect(() => {
    const controller = new AbortController()
    let timer: ReturnType<typeof setTimeout>
    async function refresh() {
      try {
        const response = await fetch('/api/preview', {
          cache: 'no-store', signal: AbortSignal.any([controller.signal, AbortSignal.timeout(4000)]),
        })
        if (!response.ok) throw new Error()
        const { name, live } = await response.json()
        setOffline(false)
        if (live) {
          setLive(true)
          return
        }
        setLatest(name)
      } catch {
        if (!controller.signal.aborted) setOffline(true)
      }
      if (!controller.signal.aborted) timer = setTimeout(refresh, 1000)
    }
    void refresh()
    return () => { controller.abort(); clearTimeout(timer) }
  }, [])

  return <main>
    <section aria-label="Video preview">
      <header><img src="/mark.svg" alt="" width="23" height="22"/>Edit <span>Preview</span></header>
      {live ? <Live/> : latest ? <Preview name={latest}/> :
        <div className="waiting">
          <div>
            <strong>Waiting for a preview</strong>
            <p>Your agent’s render will appear here.</p>
          </div>
        </div>}
      {offline && <p role="alert">Preview server unavailable. Reconnecting…</p>}
    </section>
  </main>
}

createRoot(document.getElementById('root')!).render(<StrictMode><Monitor/></StrictMode>)
