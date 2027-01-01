import { StrictMode, useEffect, useState } from 'react'
import { createRoot } from 'react-dom/client'
import '@fontsource-variable/inter'
import './style.css'
import { Live } from './Live'
import { Preview, type Render } from './Preview'
import { ReferencePicker } from './ReferencePicker'
import { Header } from './Player'
import { validDetails } from './DetailsPanel'

function Monitor() {
  const [live, setLive] = useState(false)
  const [latest, setLatest] = useState<Render>()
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
        const { name, live, details } = await response.json()
        setOffline(false)
        if (live) {
          setLive(true)
          return
        }
        const metadata = validDetails(details) ? details : undefined
        setLatest(previous => {
          if (!name) return undefined
          if (previous && previous.name === name && !!previous.details === !!metadata) return previous
          return { name, details: metadata }
        })
      } catch {
        if (!controller.signal.aborted) setOffline(true)
      }
      if (!controller.signal.aborted) timer = setTimeout(refresh, 1000)
    }
    void refresh()
    return () => { controller.abort(); clearTimeout(timer) }
  }, [])

  if (live) return <Live/>
  return <>
    {latest ? <Preview render={latest}/> : <>
      <Header title="Preview"><ReferencePicker/></Header>
      <main>
        <section className="waiting" aria-label="Video preview">
          <div>
            <h1>Waiting for a preview</h1>
            <p>Your agent’s render will appear here.</p>
          </div>
        </section>
      </main>
    </>}
    {offline && <p role="alert">Preview server unavailable. Reconnecting…</p>}
  </>
}

createRoot(document.getElementById('root')!).render(<StrictMode><Monitor/></StrictMode>)
