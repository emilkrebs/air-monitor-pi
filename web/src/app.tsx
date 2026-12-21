import { useEffect, useRef, useState } from 'preact/hooks'

type Sample = { time_ms: number; co2_ppm: number; temperature_c: number; humidity_percent: number }
type Latest = { sample: Sample | null; age_seconds: number | null; stale: boolean }
type History = { now_ms: number; window_ms: number; interval_ms: number; samples: Sample[] }
type Metric = {
  key: string
  label: string
  unit: string
  pick: (sample: Sample) => number
  digits: number
  // The y-axis starts and ends on multiples of this.
  step: number
  // Smallest y-axis span, so sensor noise doesn't look like big swings.
  minSpan: number
}

const METRICS: Metric[] = [
  { key: 'co2', label: 'CO₂', unit: 'ppm', pick: (s) => s.co2_ppm, digits: 0, step: 100, minSpan: 200 },
  { key: 'temperature', label: 'Temperature', unit: '°C', pick: (s) => s.temperature_c, digits: 1, step: 1, minSpan: 2 },
  { key: 'humidity', label: 'Humidity', unit: '%', pick: (s) => s.humidity_percent, digits: 1, step: 1, minSpan: 6 },
]

function usePoll<T>(url: string, everyMs: number) {
  const [data, setData] = useState<T>()
  const [failed, setFailed] = useState(false)
  useEffect(() => {
    let stopped = false
    let timer = 0
    let request: AbortController | undefined
    const poll = async () => {
      request = new AbortController()
      const timeout = setTimeout(() => request?.abort(), Math.max(everyMs, 5000))
      try {
        const response = await fetch(url, { signal: request.signal })
        if (!response.ok) throw new Error(`${url}: HTTP ${response.status}`)
        const json = (await response.json()) as T
        if (!stopped) {
          setData(json)
          setFailed(false)
        }
      } catch {
        if (!stopped) setFailed(true)
      } finally {
        clearTimeout(timeout)
      }
      if (!stopped) timer = window.setTimeout(poll, everyMs)
    }
    poll()
    return () => {
      stopped = true
      request?.abort()
      clearTimeout(timer)
    }
  }, [url, everyMs])
  return { data, failed }
}

function ago(seconds: number) {
  if (seconds < 90) return `${Math.round(seconds)} s`
  if (seconds < 90 * 60) return `${Math.round(seconds / 60)} min`
  return `${Math.round(seconds / 3600)} h`
}

function format(value: number, metric: Metric) {
  return `${value.toFixed(metric.digits)} ${metric.unit}`
}

export function App() {
  const latest = usePoll<Latest>('/api/latest', 2000)
  const history = usePoll<History>('/api/history', 60_000)
  const sample = latest.data?.sample ?? null
  const live = !latest.failed && !!sample && !latest.data?.stale

  const [kind, text] = latest.failed
    ? ['offline', 'Pi unreachable']
    : !latest.data
      ? ['waiting', 'Connecting…']
      : !sample
        ? ['waiting', 'Waiting for the first reading']
        : latest.data.stale
          ? ['stale', `No new reading for ${ago(latest.data.age_seconds ?? 0)}`]
          : ['live', `Live · updated ${ago(latest.data.age_seconds ?? 0)} ago`]

  useEffect(() => {
    document.title = sample
      ? `${METRICS.map((m) => format(m.pick(sample), m)).join(' · ')} – Air monitor`
      : 'Air monitor'
  }, [sample])

  return (
    <div class="app">
      <header>
        <h1>Air monitor</h1>
        <span class={`status ${kind}`} role="status">
          {text}
        </span>
      </header>
      <section class="cards">
        {METRICS.map((metric) => (
          <Card key={metric.key} metric={metric} sample={sample} live={live} history={history.data} />
        ))}
      </section>
      {METRICS.map((metric) => (
        <Chart key={metric.key} metric={metric} history={history.data} />
      ))}
      <footer>
        <a href="/readings.csv">Download the CSV log</a>
        {history.data &&
          ` · ${history.data.samples.length} samples in the last 24 h, one every ${history.data.interval_ms / 60_000} min`}
      </footer>
    </div>
  )
}

function Card({ metric, sample, live, history }: { metric: Metric; sample: Sample | null; live: boolean; history?: History }) {
  const values = history?.samples.map(metric.pick) ?? []
  return (
    <article class={`card ${metric.key}${live ? '' : ' dim'}`}>
      <h2>{metric.label}</h2>
      <p class="value">
        {sample ? metric.pick(sample).toFixed(metric.digits) : metric.digits ? '--.-' : '---'}
        <span class="unit">{metric.unit}</span>
      </p>
      <p class="range">
        {values.length
          ? `24 h: ${format(Math.min(...values), metric)} – ${format(Math.max(...values), metric)}`
          : '24 h: no data yet'}
      </p>
    </article>
  )
}

const H = 200
const PAD = { left: 40, right: 28, top: 12, bottom: 24 }
const HOUR = 3_600_000

// Draw in real pixels so labels stay readable on phones instead of scaling with the chart.
function useWidth<T extends Element>() {
  const ref = useRef<T>(null)
  const [width, setWidth] = useState(640)
  useEffect(() => {
    const observer = new ResizeObserver(([entry]) => setWidth(Math.max(entry.contentRect.width, 240)))
    observer.observe(ref.current!)
    return () => observer.disconnect()
  }, [])
  return [ref, width] as const
}

function Chart({ metric, history }: { metric: Metric; history?: History }) {
  const [ref, W] = useWidth<HTMLElement>()
  const title = `${metric.label} · last 24 h`
  if (!history?.samples.length) {
    return (
      <section ref={ref} class={`chart ${metric.key}`}>
        <h2>{title}</h2>
        <p class="empty">{history ? 'No samples logged yet. One is written every minute.' : 'Loading…'}</p>
      </section>
    )
  }

  const { now_ms, window_ms, interval_ms, samples } = history
  const start = now_ms - window_ms
  const values = samples.map(metric.pick)
  const min = Math.min(...values)
  const max = Math.max(...values)
  const pad = Math.max((max - min) * 0.15, (metric.minSpan - (max - min)) / 2, 0)
  const { step } = metric
  const lo = Math.floor((min - pad) / step) * step
  const hi = Math.max(Math.ceil((max + pad) / step) * step, lo + step)
  const x = (t: number) => PAD.left + ((t - start) / window_ms) * (W - PAD.left - PAD.right)
  const y = (v: number) => PAD.top + (1 - (v - lo) / (hi - lo)) * (H - PAD.top - PAD.bottom)

  // Start a new line segment where samples are missing (sensor failures, program restarts).
  const line = samples
    .map((s, i) => {
      const gap = i === 0 || s.time_ms - samples[i - 1].time_ms > interval_ms * 2.5
      return `${gap ? 'M' : 'L'}${x(s.time_ms).toFixed(1)},${y(metric.pick(s)).toFixed(1)}`
    })
    .join('')

  const tick = new Date(start)
  tick.setMinutes(0, 0, 0)
  do tick.setHours(tick.getHours() + 1)
  while (tick.getHours() % 6)
  const xTicks: number[] = []
  for (let t = tick.getTime(); t <= now_ms; t += 6 * HOUR) xTicks.push(t)
  const last = samples[samples.length - 1]

  return (
    <section ref={ref} class={`chart ${metric.key}`}>
      <h2>{title}</h2>
      <svg viewBox={`0 0 ${W} ${H}`} role="img" aria-label={`${title}, ${format(min, metric)} to ${format(max, metric)}`}>
        {[lo, (lo + hi) / 2, hi].map((v) => (
          <g key={v}>
            <line class="grid" x1={PAD.left} x2={W - PAD.right} y1={y(v)} y2={y(v)} />
            <text x={PAD.left - 6} y={y(v)} text-anchor="end" dominant-baseline="middle">
              {Number(v.toFixed(metric.digits))}
            </text>
          </g>
        ))}
        {xTicks.map((t) => (
          <text key={t} x={x(t)} y={H - 6} text-anchor="middle">
            {new Date(t).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })}
          </text>
        ))}
        <path class="line" d={line} />
        <circle class="dot" cx={x(last.time_ms)} cy={y(metric.pick(last))} r="3.5" />
      </svg>
    </section>
  )
}
