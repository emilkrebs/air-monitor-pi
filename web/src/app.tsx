import { areaY, defineChart, lineY } from '@tanstack/charts'
import { crosshair } from '@tanstack/charts/crosshair'
import { createChartCursor, cursorHost } from '@tanstack/charts/cursor'
import { dot } from '@tanstack/charts/dot'
import { decorative } from '@tanstack/charts/mark/decorative'
import { Chart } from '@tanstack/charts/preact'
import { scaleLinear } from '@tanstack/charts/scales/linear'
import { scaleUtc } from '@tanstack/charts/scales/time'
import { tooltip } from '@tanstack/charts/tooltip'
import { useEffect, useMemo, useState } from 'preact/hooks'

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
        <HistoryChart key={metric.key} metric={metric} history={history.data} />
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

// Hovering one chart shows the same moment on the others.
const cursor = createChartCursor<Date, number>()

type Point = { time: Date; value: number | null }

function clock(time: Date) {
  return time.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })
}

// Local full hours divisible by `every`, so ticks land on 00:00, 06:00, … in the viewer's time zone.
function hourTicks(start: number, end: number, every: number) {
  const tick = new Date(start)
  tick.setMinutes(0, 0, 0)
  do tick.setHours(tick.getHours() + 1)
  while (tick.getHours() % every)
  const ticks: Date[] = []
  for (; tick.getTime() <= end; tick.setHours(tick.getHours() + every)) ticks.push(new Date(tick))
  return ticks
}

function chartFor(metric: Metric, { now_ms, window_ms, interval_ms, samples }: History) {
  const start = now_ms - window_ms
  const values = samples.map(metric.pick)
  const min = Math.min(...values)
  const max = Math.max(...values)
  const pad = Math.max((max - min) * 0.15, (metric.minSpan - (max - min)) / 2, 0)
  const { step } = metric
  const lo = Math.floor((min - pad) / step) * step
  const hi = Math.max(Math.ceil((max + pad) / step) * step, lo + step)

  // A null value breaks the line where samples are missing (sensor failures, program restarts).
  const points: Point[] = []
  samples.forEach((s, i) => {
    const previous = samples[i - 1]
    if (previous && s.time_ms - previous.time_ms > interval_ms * 2.5) {
      points.push({ time: new Date(previous.time_ms + interval_ms), value: null })
    }
    points.push({ time: new Date(s.time_ms), value: metric.pick(s) })
  })
  const last = points[points.length - 1]

  const drawing = defineChart({
    chart: ({ width }) => ({
      marks: [
        decorative(areaY(points, { x: 'time', y1: lo, y2: 'value', fill: 'url(#fill)', fillOpacity: 1 })),
        crosshair<Date, number>({ x: { label: { format: clock } }, y: false }),
        lineY(points, { x: 'time', y: 'value', stroke: 'var(--accent)', strokeWidth: 2 }),
        decorative(dot([last], { x: 'time', y: 'value', r: 3.5, fill: 'var(--accent)' })),
      ],
      scales: {
        x: {
          scale: scaleUtc().domain([start, now_ms]),
          axis: { line: false, ticks: { values: hourTicks(start, now_ms, width < 560 ? 6 : 3), format: clock, size: 0 } },
        },
        y: {
          scale: scaleLinear().domain([lo, hi]),
          grid: { stroke: 'var(--grid)', strokeOpacity: 1 },
          axis: { line: false, ticks: { count: 4, size: 0, format: (v: number) => String(Number(v.toFixed(metric.digits))) } },
        },
      },
      gradients: [
        {
          id: 'fill',
          x1: 0,
          y1: 0,
          x2: 0,
          y2: 1,
          stops: [
            { offset: 0, color: 'var(--accent)', opacity: 0.3 },
            { offset: 1, color: 'var(--accent)', opacity: 0 },
          ],
        },
      ],
      clip: true,
      theme: { foreground: 'var(--text)', muted: 'var(--muted)' },
    }),
  })
  return defineChart(drawing, {
    focus: 'nearest-x',
    maxFocusDistance: Number.POSITIVE_INFINITY,
    cursor: { use: cursorHost, controller: cursor, mode: 'focus', match: 'x' },
    tooltip: {
      use: tooltip,
      placement: ['top', 'right', 'left', 'bottom'],
      content: ([point]) => ({
        title: point.xValue.toLocaleString([], { weekday: 'short', hour: '2-digit', minute: '2-digit' }),
        rows: [{ label: metric.label, value: format(point.yValue, metric), color: 'var(--accent)' }],
      }),
    },
  })
}

function HistoryChart({ metric, history }: { metric: Metric; history?: History }) {
  const definition = useMemo(() => (history?.samples.length ? chartFor(metric, history) : null), [metric, history])
  const title = `${metric.label} · last 24 h`
  const values = history?.samples.map(metric.pick) ?? []
  return (
    <section class={`chart ${metric.key}`}>
      <h2>{title}</h2>
      {definition ? (
        <Chart
          definition={definition}
          height={220}
          ariaLabel={title}
          ariaDescription={`${format(Math.min(...values), metric)} to ${format(Math.max(...values), metric)}`}
        />
      ) : (
        <p class="empty">{history ? 'No samples logged yet. One is written every minute.' : 'Loading…'}</p>
      )}
    </section>
  )
}
