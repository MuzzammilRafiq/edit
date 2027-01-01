import { memo } from 'react'
import { AudioLines, Image, Play, Type, Video } from 'lucide-react'
import type { Details } from './playback'

export function time(seconds: number) {
  const pad = (n: number) => String(Math.floor(n)).padStart(2, '0')
  return pad(seconds / 60) + ':' + pad(seconds % 60)
}

export function title(id: string) {
  return id.replace(/[-_]+/g, ' ').replace(/^./, c => c.toUpperCase())
}

// External renderers can leave absent or incomplete metadata alongside a playable file.
export function validDetails(data?: Details): data is Details {
  const pair = (value: number[]) => Array.isArray(value) && value.length === 2
    && value.every(n => Number.isFinite(n) && n > 0)
  const span = (s: { id: string, start: number, end: number }) => typeof s?.id === 'string'
    && Number.isFinite(s.start) && Number.isFinite(s.end) && s.end > s.start
  return !!data && typeof data.name === 'string' && pair(data.size) && pair(data.rate)
    && (data.frames == null || (Number.isSafeInteger(data.frames) && data.frames > 0))
    && Array.isArray(data.scenes) && data.scenes.every(s => typeof s?.id === 'string'
      && Number.isFinite(s.start) && (s.clip == null || typeof s.clip === 'string'))
    && (data.layers == null || (Array.isArray(data.layers) && data.layers.every(l => span(l)
      && (l.clip == null || typeof l.clip === 'string') && (!l.contain || pair(l.contain))
      && (!l.rect || (Array.isArray(l.rect) && l.rect.length === 4 && l.rect.every(Number.isFinite))))))
    && (data.sounds == null || (Array.isArray(data.sounds) && data.sounds.every(s => span(s) && typeof s.file === 'string')))
    && Array.isArray(data.assets) && data.assets.every(a => typeof a?.file === 'string' && Object.hasOwn(kinds, a.kind))
}

const kinds = {
  video: { icon: Video, label: 'Video' },
  audio: { icon: AudioLines, label: 'Audio' },
  image: { icon: Image, label: 'Image' },
  font: { icon: Type, label: 'Font' },
}

function Asset({ asset, related }: { asset: Details['assets'][number], related: boolean }) {
  const { file, kind, audio, soundtrack } = asset
  const { icon: Icon, label } = kinds[kind]
  const role = soundtrack ? 'Soundtrack' : kind === 'video' && audio ? 'With audio'
    : kind === 'font' || kind === 'image' ? 'Registered' : undefined
  return <li title={label + ' · ' + file} data-asset={file} data-related={related}
    data-reference={label + ' · assets/' + file + (role ? ' · ' + role : '')}>
    <Icon size={15}/>
    <strong>{file.split('/').pop()}</strong>
    {role && <span>{role}</span>}
  </li>
}

const Assets = memo(function Assets({ assets, hoveredAsset }: { assets: Details['assets'], hoveredAsset?: string }) {
  const order = Object.keys(kinds)
  const sorted = [...assets].sort((a, b) => order.indexOf(a.kind) - order.indexOf(b.kind))
  return <section>
    <h2>Assets <span>{assets.length}</span></h2>
    {assets.length ? <ul>{sorted.map((asset, i) => <Asset key={i} asset={asset} related={hoveredAsset === asset.file}/>)}</ul>
      : <p>No external assets</p>}
  </section>
})

export function DetailsPanel({ details, position, seek, hoveredAsset }: {
  hoveredAsset?: string
  details: Details, position: number, seek: (time: number) => void
}) {
  const { size, rate, scenes, assets } = details
  const fps = rate[0] / rate[1]
  const frame = Math.floor(position * fps + 1e-7)
  return <aside aria-label="Project details">
    <section>
      <h2>Film details</h2>
      <dl>
        <div><dt>Resolution</dt><dd>{size.join(' × ')}</dd></div>
        <div><dt>Frame rate</dt><dd>{Number(fps.toFixed(3))} fps</dd></div>
        <div><dt>Audio</dt><dd>{assets.some(a => a.audio) ? 'Stereo' : 'None'}</dd></div>
      </dl>
    </section>
    <section>
      <h2>Scenes <span>{scenes.length}</span></h2>
      <div className="scenes">
        {scenes.map(({ id, start }, i) => {
          const current = frame >= start && (!scenes[i + 1] || frame < scenes[i + 1].start)
          return <button key={id} title={id} data-reference={`Scene "${id}" · film frame ${(details.startFrame ?? 0) + start}`}
            aria-current={current ? 'true' : undefined}
            onClick={() => seek(start / fps)}>
            <span>{current ? <Play size={12} fill="currentColor"/> : String(i + 1).padStart(2, '0')}</span>
            <strong>{title(id)}</strong>
            <time>{time(start / fps)}</time>
          </button>
        })}
      </div>
    </section>
    <Assets assets={assets} hoveredAsset={hoveredAsset}/>
  </aside>
}
