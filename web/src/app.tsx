import { areaY, defineChart, lineY, ruleX, ruleY, type ChartBounds } from '@tanstack/charts'
import { crosshair } from '@tanstack/charts/crosshair'
import { createChartCursor, cursorHost } from '@tanstack/charts/cursor'
import { dot } from '@tanstack/charts/dot'
import { decorative } from '@tanstack/charts/mark/decorative'
import { Chart } from '@tanstack/charts/preact'
import { scaleLinear } from '@tanstack/charts/scales/linear'
import { scaleUtc } from '@tanstack/charts/scales/time'
import { tooltip } from '@tanstack/charts/tooltip'
import { useEffect, useMemo, useRef, useState } from 'preact/hooks'

type Sample = { time_ms: number; co2_ppm: number; temperature_c: number; humidity_percent: number }
type Latest = { sample: Sample | null; age_seconds: number | null; stale: boolean }
type StartEvent = { time_ms: number; kind: 'restart' | 'boot' }
type History = { now_ms: number; window_ms: number; interval_ms: number; samples: Sample[]; events: StartEvent[] }
type Metric = {
  key: string
  label: string
  unit: string
  pick: (sample: Sample) => number
  digits: number
  reference: {
    min?: number
    max: number
    limit: number
    note: string
    sources: { label: string; url: string }[]
  }
  // The y-axis starts and ends on multiples of this.
  step: number
  // Smallest y-axis span, so sensor noise doesn't look like big swings.
  minSpan: number
}

const METRICS: Metric[] = [
  {
    key: 'co2',
    label: 'CO₂',
    unit: 'ppm',
    pick: (s) => s.co2_ppm,
    digits: 0,
    reference: {
      max: 780,
      limit: 1000,
      note: 'Sleep: best sleep efficiency ≤ 780 ppm; −1.8 % at 780–980, −4 % above 1,500 ppm',
      sources: [{ label: 'Basner 2023', url: 'https://pubmed.ncbi.nlm.nih.gov/37076419/' }],
    },
    step: 100,
    minSpan: 200,
  },
  {
    key: 'temperature',
    label: 'Temperature',
    unit: '°C',
    pick: (s) => s.temperature_c,
    digits: 1,
    reference: {
      min: 18,
      max: 25,
      limit: 25,
      note: 'Sleep: efficiency drops above ~25 °C; 18 °C WHO cold-season minimum',
      sources: [
        { label: 'Basner 2023', url: 'https://pubmed.ncbi.nlm.nih.gov/37076419/' },
        { label: 'WHO', url: 'https://www.who.int/publications/i/item/9789241550376' },
      ],
    },
    step: 1,
    minSpan: 2,
  },
  {
    key: 'humidity',
    label: 'Humidity',
    unit: '%',
    pick: (s) => s.humidity_percent,
    digits: 1,
    reference: {
      min: 30,
      max: 50,
      limit: 60,
      note: '30–50% indoor target; keep below 60% to reduce mold risk',
      sources: [{ label: 'EPA', url: 'https://www.epa.gov/mold/interactive-mold-house-tour' }],
    },
    step: 1,
    minSpan: 6,
  },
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
      <HistoryCharts history={history.data} />
      {history.data && <Events history={history.data} />}
      <footer>
        <a href="/readings.csv">Download the CSV log</a>
        {' · '}
        <a href="/events.csv">Restart log</a>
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

function stamp(time: Date | number) {
  return new Date(time).toLocaleString([], { weekday: 'short', hour: '2-digit', minute: '2-digit' })
}

// Coarser than `ago`: hours keep their minutes so a long gap stays readable.
function span(seconds: number) {
  if (seconds < 90) return `${Math.round(seconds)} s`
  const minutes = Math.round(seconds / 60)
  if (minutes < 90) return `${minutes} min`
  return `${Math.floor(minutes / 60)} h ${minutes % 60} min`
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

type Selection = { duration: number; end?: number }

function timeframe(history: History, selection: Selection | undefined, select: (next?: Selection) => void) {
  const { now_ms, window_ms, interval_ms } = history
  const earliest = now_ms - window_ms
  const minimum = Math.min(window_ms, 10 * interval_ms)
  const duration = Math.min(selection?.duration ?? window_ms, window_ms)
  // Follow new samples at the live edge, but keep a historical view fixed until it expires.
  const end = Math.max(earliest + duration, Math.min(selection?.end ?? now_ms, now_ms))
  const start = end - duration
  const inView = ({ time_ms }: Sample | StartEvent) => time_ms >= start && time_ms <= end

  function move(nextEnd: number, nextDuration = duration) {
    const bounded = Math.max(earliest + nextDuration, Math.round(nextEnd))
    select({ duration: nextDuration, end: bounded >= now_ms ? undefined : bounded })
  }

  function zoom(factor: number, anchor = end === now_ms ? 1 : 0.5) {
    const next = Math.max(minimum, Math.min(window_ms, Math.round(duration * factor)))
    move(end + (next - duration) * (1 - anchor), next)
  }

  return {
    start, end, duration, interval_ms, move, zoom,
    samples: history.samples.filter(inView),
    events: history.events.filter(inView),
    full: duration === window_ms,
    canZoomIn: duration > minimum,
    canGoEarlier: start > earliest,
    canGoLater: end < now_ms,
    label: duration === window_ms ? 'last 24 h' : `${stamp(start)} – ${stamp(end)}`,
  }
}

type Timeframe = ReturnType<typeof timeframe>

function HistoryCharts({ history }: { history?: History }) {
  const [selection, select] = useState<Selection>()
  const view = useMemo(
    () => history?.samples.length ? timeframe(history, selection, select) : undefined,
    [history, selection],
  )
  return (
    <>
      {view && (
        <div class="timeframe" role="group" aria-label="Chart timeframe">
          <span>Drag to pan · Ctrl/⌘ + scroll to zoom</span>
          <div class="time-controls">
            <button disabled={!view.canGoEarlier} onClick={() => view.move(view.end - view.duration / 2)} aria-label="Pan earlier">←</button>
            <button disabled={!view.canGoLater} onClick={() => view.move(view.end + view.duration / 2)} aria-label="Pan later">→</button>
            <button disabled={view.full} onClick={() => view.zoom(2)} aria-label="Zoom out">−</button>
            <button disabled={!view.canZoomIn} onClick={() => view.zoom(0.5)} aria-label="Zoom in">+</button>
            <button disabled={view.full} onClick={() => select(undefined)}>Reset 24 h</button>
          </div>
        </div>
      )}
      {METRICS.map((metric) => (
        <HistoryChart key={metric.key} metric={metric} view={view} loading={!history} />
      ))}
    </>
  )
}

function chartFor(metric: Metric, { start, end, interval_ms, samples, events }: Timeframe) {
  const values = samples.map(metric.pick)
  const min = values.length ? Math.min(...values) : metric.reference.max
  const max = values.length ? Math.max(...values) : metric.reference.max
  const pad = Math.max((max - min) * 0.15, (metric.minSpan - (max - min)) / 2, 0)
  const { step } = metric
  const dataLo = Math.floor((min - pad) / step) * step
  const dataHi = Math.ceil((max + pad) / step) * step
  const lo = Math.min(dataLo, metric.reference.min ?? metric.reference.max, metric.reference.limit)
  const hi = Math.max(dataHi, lo + step, metric.reference.max, metric.reference.limit)
  const rangePoints = [
    { time: new Date(start), low: metric.reference.min ?? lo, high: metric.reference.max },
    { time: new Date(end), low: metric.reference.min ?? lo, high: metric.reference.max },
  ]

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
  const starts = events.map((event) => ({ time: new Date(event.time_ms) }))

  const drawing = defineChart({
    chart: ({ width }) => ({
      marks: [
        decorative(areaY(points, { x: 'time', y1: lo, y2: 'value', fill: 'url(#fill)', fillOpacity: 1 })),
        decorative(areaY(rangePoints, { x: 'time', y1: 'low', y2: 'high', fill: 'var(--reference-band)', fillOpacity: 1 })),
        decorative(ruleY([metric.reference.limit], { stroke: 'var(--reference-line)', strokeDasharray: '4 4', strokeWidth: 1 })),
        decorative(ruleX(starts, { x: 'time', stroke: 'var(--event-line)', strokeDasharray: '3 3', strokeWidth: 1, strokeOpacity: 1 })),
        crosshair<Date, number>({ x: { label: { format: clock } }, y: false }),
        lineY(points, { x: 'time', y: 'value', stroke: 'var(--accent)', strokeWidth: 2 }),
        decorative(dot(last ? [last] : [], { x: 'time', y: 'value', r: 3.5, fill: 'var(--accent)' })),
      ],
      scales: {
        x: {
          scale: scaleUtc().domain([start, end]),
          axis: {
            line: false,
            ticks: {
              ...(end - start >= 12 * 3_600_000
                ? { values: hourTicks(start, end, width < 560 ? 6 : 3) }
                : { count: width < 560 ? 4 : 8 }),
              format: clock,
              size: 0,
            },
          },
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
        title: stamp(point.xValue),
        rows: [{ label: metric.label, value: format(point.yValue, metric), color: 'var(--accent)' }],
      }),
    },
  })
}

function HistoryChart({ metric, view, loading }: { metric: Metric; view?: Timeframe; loading: boolean }) {
  const definition = useMemo(() => (view ? chartFor(metric, view) : null), [metric, view])
  const plot = useRef<ChartBounds | null>(null)
  const pointers = useRef(new Map<number, number>()).current
  const title = `${metric.label} · ${view?.label ?? 'last 24 h'}`
  const values = view?.samples.map(metric.pick) ?? []
  const description = values.length
    ? `${format(Math.min(...values), metric)} to ${format(Math.max(...values), metric)}`
    : 'No samples in this timeframe'
  return (
    <section class={`chart ${metric.key}`}>
      <h2>{title}</h2>
      {view && definition ? (
        <div
          class={`plot${view.full ? '' : ' pannable'}`}
          onWheel={(event) => {
            if (!(event.ctrlKey || event.metaKey) || !plot.current) return
            event.preventDefault()
            const x = event.clientX - event.currentTarget.getBoundingClientRect().left - plot.current.x
            const anchor = Math.max(0, Math.min(1, x / plot.current.width))
            const delta = event.deltaY * (event.deltaMode === 0 ? 1 : 16)
            view.zoom(2 ** (delta / 240), anchor)
          }}
          onPointerDown={(event) => {
            if (event.button !== 0) return
            event.currentTarget.setPointerCapture(event.pointerId)
            pointers.set(event.pointerId, event.clientX)
          }}
          onPointerMove={(event) => {
            const previous = pointers.get(event.pointerId)
            if (previous === undefined || !plot.current) return
            pointers.set(event.pointerId, event.clientX)
            if (pointers.size === 1 && !view.full) {
              view.move(view.end + (previous - event.clientX) * view.duration / plot.current.width)
            } else if (pointers.size === 2) {
              const [a, b] = pointers.values()
              const other = a === event.clientX ? b : a
              const distance = Math.abs(event.clientX - other)
              if (distance > 0) {
                const x = other - event.currentTarget.getBoundingClientRect().left - plot.current.x
                view.zoom(Math.abs(previous - other) / distance, x / plot.current.width)
              }
            }
          }}
          onLostPointerCapture={(event) => pointers.delete(event.pointerId)}
        >
          <Chart
            definition={definition}
            height={220}
            ariaLabel={title}
            ariaDescription={`${metric.reference.note}. ${description}`}
            onRender={({ scene }) => { plot.current = scene.chart }}
          />
          {!values.length && <p class="empty">{description}</p>}
        </div>
      ) : (
        <p class="empty">{loading ? 'Loading…' : 'No samples logged yet. One is written every minute.'}</p>
      )}
      <p class="chart-reference">
        <span class="reference-swatch" aria-hidden="true" />
        <span class="reference-line" aria-hidden="true" />
        <span>{metric.reference.note}</span>
        {metric.reference.sources.map((source) => (
          <a href={source.url} target="_blank" rel="noreferrer">
            {source.label}
          </a>
        ))}
      </p>
    </section>
  )
}

function Events({ history }: { history: History }) {
  const { events, samples, interval_ms } = history
  return (
    <section class="events">
      <h2>Restarts &amp; power cycles · last 24 h</h2>
      {events.length ? (
        <ul>
          {events.map((event) => {
            let before: Sample | undefined
            for (const sample of samples) if (sample.time_ms < event.time_ms) before = sample
            const gap = before ? event.time_ms - before.time_ms : 0
            return (
              <li key={`${event.time_ms}-${event.kind}`}>
                <strong>{event.kind === 'boot' ? 'Boot' : 'Restart'}</strong>
                <span class="event-time">{stamp(event.time_ms)}</span>
                {before && gap > interval_ms * 2.5 && (
                  <span class="event-gap">
                    last reading {stamp(before.time_ms)} · no data {span(gap / 1000)}
                  </span>
                )}
                {!before && event.kind === 'boot' && (
                  <span class="event-gap">no earlier reading in the last 24 h</span>
                )}
              </li>
            )
          })}
        </ul>
      ) : (
        <p class="empty">None in the last 24 h.</p>
      )}
      <p class="event-note">Dashed vertical lines on the charts mark these times.</p>
    </section>
  )
}
