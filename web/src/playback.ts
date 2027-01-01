import { compositor } from './compositor'

interface Film {
  revision: number
  width: number
  height: number
  frames: number
  rate: [number, number]
  audio: boolean
  chunk: number
}

export interface Status {
  playing: boolean
  position: number
  duration: number
  portrait: boolean
  error?: string
}

// A single outstanding request bounds the work left over after a seek.
// Epochs discard a late reply even when the user scrubs back to the same frame.
export function playback(canvas: HTMLCanvasElement, update: (state: Status) => void) {
  const paint = compositor(canvas)
  let socket: WebSocket
  let film: Film | undefined
  let retry = 0
  let disposed = false
  let animation = 0
  let fps = 1
  let epoch = 0
  let playing = false
  let position = 0
  let shown = -1
  let next = 0
  let quality = 0
  let pending: { epoch: number; kind: number; index: number } | undefined
  const frames = new Map<number, ArrayBuffer>()
  let context: AudioContext | undefined
  const sources = new Set<AudioBufferSourceNode>()
  let sound = 0
  let origin: number | undefined
  let error: string | undefined
  let buildError: string | undefined
  const now = () => (film?.audio && context ? context.currentTime : performance.now() / 1000)
  const index = () => Math.min(film!.frames - 1, Math.floor(position * fps + 1e-7))

  function report() {
    update({
      playing,
      position,
      error,
      duration: film ? film.frames / fps : 0,
      portrait: !!film && film.height > film.width,
    })
  }

  function stop() {
    cancelAnimationFrame(animation)
    for (const source of sources) source.stop()
    sources.clear()
    frames.clear()
    origin = undefined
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
    report()
    pump()
  }

  function toggle() {
    if (!film) return
    seek(position >= film.frames / fps ? 0 : position, !playing)
  }

  function fail(reason: unknown) {
    stop()
    error = String(reason)
    report()
  }

  function pump() {
    if (!film || pending || socket.readyState !== WebSocket.OPEN) return
    let kind = quality
    let at = next
    if (!playing) {
      if (shown === index()) return
      at = index()
    } else if (film.audio && sound < film.frames && sound / fps - position < 0.85) {
      kind = 2
      at = sound
    } else {
      at = Math.max(next, index())
      if (at >= film.frames || at > index() + 5) return
      next = at + 1
    }
    pending = { epoch, kind, index: at }
    socket.send(JSON.stringify([film.revision, kind, at]))
  }

  function schedule(data: ArrayBuffer, at: number) {
    const ctx = context!
    const pcm = new Float32Array(data)
    const buffer = ctx.createBuffer(2, pcm.length / 2, 48000)
    for (let channel = 0; channel < 2; channel++) {
      const out = buffer.getChannelData(channel)
      for (let i = 0; i < out.length; i++) out[i] = pcm[i * 2 + channel]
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
  }

  function show(data: ArrayBuffer, at: number) {
    paint(data, film!.width, film!.height)
    shown = at
    canvas.dataset.frame = String(at)
    canvas.dataset.revision = String(film!.revision)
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
      report()
    }
    pump()
    animation = requestAnimationFrame(tick)
  }

  function receive(data: string | ArrayBuffer) {
    if (typeof data === 'string') {
      const message = JSON.parse(data)
      if (message.failed) {
        const current = pending?.epoch === epoch
        pending = undefined
        if (current) fail(message.failed)
        else pump()
        return
      }
      error = buildError = message.error?.slice(0, 500)
      if (!message.film || film?.revision === message.film.revision) return report()
      const replacement: Film = message.film
      pending = undefined
      film = replacement
      fps = film.rate[0] / film.rate[1]
      seek(position, false)
      return
    }
    const request = pending
    pending = undefined
    if (request?.epoch === epoch && film) {
      if (request.kind === 2) schedule(data, request.index)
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
      pending = undefined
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
