import { compositor } from './compositor'

export type Rect = [number, number, number, number]

interface Span {
  id: string
  start: number
  end: number
}

export interface Layer extends Span {
  clip?: string
  rect?: Rect | null
  contain?: [number, number] | null
}

export interface Hit {
  id: string
  bounds: Rect
  runs: [number, number, number][]
}

export interface Details {
  name: string
  size: [number, number]
  rate: [number, number]
  startFrame: number
  frames: number
  scenes: { id: string; start: number; clip?: string }[]
  layers?: Layer[]
  sounds?: (Span & { file: string })[]
  assets: {
    file: string
    kind: 'video' | 'audio' | 'image' | 'font'
    audio: boolean
    soundtrack: boolean
  }[]
}

interface Film {
  details: Details
  revision: number
  width: number
  height: number
  frames: number
  rate: [number, number]
  audio: boolean
  chunk: number
}

export interface Status {
  hits?: Hit[]
  playing: boolean
  position: number
  duration: number
  details?: Details
  error?: string
}

// Pipelined requests during playback hide transport latency behind frame decode,
// while epochs cleanly discard stale replies across seeks and reloads.
export function playback(canvas: HTMLCanvasElement, update: (state: Status) => void) {
  const paint = compositor(canvas)
  let socket: WebSocket
  let film: Film | undefined
  let retry = 0
  let disposed = false
  let animation = 0
  let inspectTimer = 0
  let hits: Hit[] | undefined
  let fps = 1
  let epoch = 0
  let playing = false
  let position = 0
  let shown = -1
  let next = 0
  let quality = 0
  const inflight: Array<{ epoch: number; kind: number; index: number }> = []
  const frames = new Map<number, ArrayBuffer>()
  let context: AudioContext | undefined
  const sources = new Set<AudioBufferSourceNode>()
  let sound = 0
  let audioRequested = -1
  let origin: number | undefined
  let error: string | undefined
  let buildError: string | undefined
  let lastReportMs = 0
  const now = () => (film?.audio && context ? context.currentTime : performance.now() / 1000)
  const index = () => Math.min(film!.frames - 1, Math.floor(position * fps + 1e-7))

  function report(force = true) {
    const t = performance.now()
    if (!force && t - lastReportMs < 100) return
    lastReportMs = t
    update({
      hits,
      playing,
      position,
      error,
      duration: film ? film.frames / fps : 0,
      details: film?.details,
    })
  }

  function stop() {
    cancelAnimationFrame(animation)
    clearTimeout(inspectTimer)
    hits = undefined
    for (const source of sources) source.stop()
    sources.clear()
    frames.clear()
    origin = undefined
    audioRequested = -1
    playing = false
    epoch++
  }

  function seek(seconds: number, play = playing) {
    stop()
    if (!film) return
    error = buildError
    position = Math.min(seconds, film.frames / fps)
    playing = play
    quality = 0
    shown = -1
    next = sound = index()
    if (playing) {
      position = next / fps
      if (film.audio) {
        context ??= new AudioContext({ sampleRate: 48000 })
        void context.resume().catch(fail)
      }
      animation = requestAnimationFrame(tick)
    }
    report(true)
    pump()
  }

  function toggle() {
    if (!film) return
    seek(position >= film.frames / fps ? 0 : position, !playing)
  }

  function fail(reason: unknown) {
    stop()
    error = String(reason)
    report(true)
  }

  function pump() {
    if (!film || socket.readyState !== WebSocket.OPEN) return
    const limit = playing ? 3 : 1
    while (inflight.length < limit) {
      let kind = quality
      let at = next
      if (!playing) {
        if (shown === index() || inflight.some((r) => r.epoch === epoch && r.index === index()))
          return
        at = index()
      } else if (
        film.audio &&
        sound < film.frames &&
        audioRequested !== sound &&
        sound / fps - position < 0.85
      ) {
        kind = 2
        at = sound
        audioRequested = sound
      } else {
        at = Math.max(next, index())
        if (at >= film.frames || at > index() + 8) return
        next = at + 1
      }
      inflight.push({ epoch, kind, index: at })
      socket.send(JSON.stringify([film.revision, kind, at]))
    }
  }

  function schedule(data: ArrayBuffer, at: number) {
    const ctx = context!
    const pcm = new Float32Array(data)
    const buffer = ctx.createBuffer(2, pcm.length / 2, 48000)
    const left = buffer.getChannelData(0)
    const right = buffer.getChannelData(1)
    for (let i = 0; i < left.length; i++) {
      left[i] = pcm[i * 2]
      right[i] = pcm[i * 2 + 1]
    }
    const source = ctx.createBufferSource()
    source.buffer = buffer
    source.connect(ctx.destination)
    sources.add(source)
    source.onended = () => sources.delete(source)
    // Rebase on underrun so pictures can never run away from the audio.
    const time = Math.floor((at * 48000) / fps) / 48000
    if (origin === undefined || origin + time < now()) origin = now() + 0.04 - time
    source.start(origin + time)
    sound = Math.min(film!.frames, at + film!.chunk)
    audioRequested = -1
  }

  function show(data: ArrayBuffer, at: number) {
    paint(data, film!.width, film!.height)
    shown = at
    canvas.dataset.frame = String(at)
    canvas.dataset.revision = String(film!.revision)
    // Only inspect a settled frame. Scrubbing and playback never wait on layer masks.
    if (!playing && film!.details.layers?.some(l => l.start <= at && at < l.end)) {
      inspectTimer = window.setTimeout(() => {
        if (!film || socket.readyState !== WebSocket.OPEN) return
        inflight.push({ epoch, kind: 3, index: at })
        socket.send(JSON.stringify([film.revision, 3, at]))
      }, 100)
    }
  }

  function tick() {
    if (!film || !playing) return
    if (origin !== undefined) {
      position = Math.min(
        (film.audio ? sound : film.frames) / fps,
        Math.max(position, now() - origin),
      )
      const target = index()
      let candidate = -1
      for (const at of frames.keys()) if (at <= target) candidate = at
      if (candidate >= 0) {
        show(frames.get(candidate)!, candidate)
        for (const at of frames.keys()) if (at <= candidate) frames.delete(at)
      }
      if (target - shown > 2 && shown >= 0) quality = 1
      if (position >= film.frames / fps) {
        seek(position, false)
        return
      }
      report(false)
    }
    pump()
    animation = requestAnimationFrame(tick)
  }

  function receive(data: string | ArrayBuffer) {
    if (typeof data === 'string') {
      const message = JSON.parse(data)
      if (message.failed) {
        const req = inflight.shift()
        if (req?.epoch === epoch && req.kind !== 3) fail(message.failed)
        else pump()
        return
      }
      error = buildError = message.error?.slice(0, 500)
      if (!message.film || film?.revision === message.film.revision) return report(true)
      const replacement: Film = message.film
      inflight.length = 0
      film = replacement
      fps = film.rate[0] / film.rate[1]
      seek(position, false)
      return
    }
    const request = inflight.shift()
    if (request?.epoch === epoch && film) {
      if (request.kind === 3) {
        hits = JSON.parse(new TextDecoder().decode(data))
        report()
      } else if (request.kind === 2) schedule(data, request.index)
      else if (!playing) show(data, request.index)
      else {
        frames.set(request.index, data)
        if (!film.audio && origin === undefined) origin = now() - position
      }
    }
    pump()
  }

  function connect() {
    socket = new WebSocket(new URL('/api/live', location.href))
    socket.binaryType = 'arraybuffer'
    socket.onmessage = (event) => {
      if (disposed) return
      try {
        receive(event.data)
      } catch (e) {
        fail(e)
      }
    }
    socket.onclose = () => {
      if (disposed) return
      film = undefined
      inflight.length = 0
      fail('Preview server unavailable. Reconnecting…')
      retry = window.setTimeout(connect, 1000)
    }
  }
  connect()
  return {
    toggle,
    seek,
    dispose() {
      disposed = true
      stop()
      clearTimeout(retry)
      socket.close()
      void context?.close()
    },
  }
}
