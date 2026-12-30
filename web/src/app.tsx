import { areaY, defineChart, lineY, ruleY, type ChartBounds } from '@tanstack/charts'
import { crosshair } from '@tanstack/charts/crosshair'
import { createChartCursor, cursorHost } from '@tanstack/charts/cursor'
import { dot } from '@tanstack/charts/dot'
import { focusNearestX } from '@tanstack/charts/focus'
import { decorative } from '@tanstack/charts/mark/decorative'
import { Chart } from '@tanstack/charts/preact'
import { scaleLinear } from '@tanstack/charts/scales/linear'
import { scaleUtc } from '@tanstack/charts/scales/time'
import { tooltip } from '@tanstack/charts/tooltip'
import { useEffect, useMemo, useRef, useState } from 'preact/hooks'

type Sample = { time_ms: number; co2_ppm: number; temperature_c: number; humidity_percent: number }
type Profiles = { active: number; names: string[] }
type Latest = { sample: Sample | null; age_seconds: number | null; stale: boolean; profiles: Profiles }
type ProfileChange =
  | { action: 'switch'; id: number }
  | { action: 'create'; name: string }
  | { action: 'rename'; id: number; name: string }
type StartEvent = { time_ms: number; kind: 'restart' | 'boot' }
type History = {
  now_ms: number
  first_ms: number
  last_ms: number
  interval_ms: number
  // Spacing of the returned samples: the log interval, or wider when the server averaged them.
  step_ms: number
  total: number
  from_ms: number
  to_ms: number
  samples: Sample[]
  events: StartEvent[]
}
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
  const [revision, setRevision] = useState(0)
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
  }, [url, everyMs, revision])
  return { data, failed, refresh: () => setRevision((n) => n + 1) }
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
  const profiles = latest.data?.profiles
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
      {profiles && (
        <div class="dashboard" key={profiles.active}>
          <ProfilePicker profiles={profiles} refresh={latest.refresh} />
          <Readings profile={profiles.active} sample={sample} live={live} />
        </div>
      )}
    </div>
  )
}

function ProfilePicker({ profiles: { active, names }, refresh }: { profiles: Profiles; refresh: () => void }) {
  const [editing, setEditing] = useState<'create' | 'rename'>()
  const [name, setName] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')

  async function change(request: ProfileChange) {
    setBusy(true)
    setError('')
    try {
      const response = await fetch('/api/profiles', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(request),
      })
      if (!response.ok) {
        setError(await response.text())
        return
      }
      setEditing(undefined)
      refresh()
    } catch {
      setError('Could not confirm the profile change. Check the connection to the Pi.')
    } finally {
      setBusy(false)
    }
  }

  return (
    <section class="profiles" aria-label="Recording profile">
      <div class="profile-controls">
        <label for="profile">Recording to</label>
        <select id="profile" value={active} disabled={busy || !!editing} onChange={(event) => {
          const id = Number(event.currentTarget.value)
          event.currentTarget.value = String(active)
          change({ action: 'switch', id })
        }}>
          {names.map((label, id) => <option key={id} value={id}>{label}</option>)}
        </select>
        {!editing && (
          <>
            <button disabled={busy} onClick={() => {
              setError('')
              setName('')
              setEditing('create')
            }}>New profile</button>
            <button disabled={busy} onClick={() => {
              setError('')
              setName(names[active])
              setEditing('rename')
            }}>Rename</button>
          </>
        )}
      </div>
      {editing && (
        <form class="profile-controls" onSubmit={(event) => {
          event.preventDefault()
          change(editing === 'create' ? { action: editing, name } : { action: editing, id: active, name })
        }}>
          <input aria-label="Profile name" placeholder="Room or borrower" autoFocus required maxLength={40}
            disabled={busy} value={name} onInput={(event) => setName(event.currentTarget.value)} />
          <button disabled={busy || !name.trim()}>{editing === 'create' ? 'Create and switch' : 'Save name'}</button>
          <button type="button" disabled={busy} onClick={() => {
            setError('')
            setEditing(undefined)
          }}>Cancel</button>
        </form>
      )}
      <p>Switching changes where the Pi saves readings for everyone. Anyone with dashboard access can switch profiles.</p>
      {error && <p role="alert">{error}</p>}
    </section>
  )
}

function Readings({ profile, sample, live }: { profile: number; sample: Sample | null; live: boolean }) {
  // Reload the last 24 h as soon as the first measurement arrives after a switch.
  const summary = usePoll<History>(`/api/history?profile=${profile}`, sample ? 60_000 : 2000)
  const [selection, select] = useState<Selection>()
  const view = useTimeframe(summary.data, selection, select, profile)
  return (
    <>
      <section class="cards">
        {METRICS.map((metric) => (
          <Card key={metric.key} metric={metric} sample={sample} live={live} view={view} />
        ))}
      </section>
      {summary.failed && <p role="alert">Could not refresh the profile history.</p>}
      <HistoryCharts view={view} />
      {view && <Events view={view} />}
      <footer>
        <a href={`/readings.csv?profile=${profile}`}>Download the CSV log</a>
        {' · '}
        <a href={`/events.csv?profile=${profile}`}>Restart log</a>
        {summary.data &&
          ` · ${summary.data.total} samples since ${stamp(summary.data.first_ms)}, one every ${summary.data.interval_ms / 60_000} min`}
      </footer>
    </>
  )
}

function Card({ metric, sample, live, view }: { metric: Metric; sample: Sample | null; live: boolean; view?: Timeframe }) {
  // The average and range follow the timeframe selected on the charts.
  const values = view?.samples.map(metric.pick) ?? []
  const average = values.length ? values.reduce((sum, value) => sum + value, 0) / values.length : undefined
  const period = !view ? '' : view.full ? 'all data' : view.isLast24h ? '24 h' : `${view.duration / 3_600_000 < 24 ? `${Math.round(view.duration / 3_600_000)} h` : `${Math.round(view.duration / DAY_MS)} d`} view`
  return (
    <article class={`card ${metric.key}${live ? '' : ' dim'}`}>
      <h2>{metric.label}</h2>
      <p class="value">
        {sample ? metric.pick(sample).toFixed(metric.digits) : metric.digits ? '--.-' : '---'}
        <span class="unit">{metric.unit}</span>
      </p>
      <p class="range">
        {average === undefined ? (
          'No data in this timeframe'
        ) : (
          <>
            {period} avg {format(average, metric)}
            <br />
            range {Math.min(...values).toFixed(metric.digits)}–{format(Math.max(...values), metric)}
            {view?.pending ? ' · loading…' : ''}
          </>
        )}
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
  return new Date(time).toLocaleString([], {
    weekday: 'short', month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit',
  })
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

// Local midnights divisible by a day step, so a multi-day view stays readable.
function dayTicks(start: number, end: number, width: number) {
  const days: Date[] = []
  const tick = new Date(start)
  tick.setHours(0, 0, 0, 0)
  tick.setDate(tick.getDate() + 1)
  for (; tick.getTime() <= end; tick.setDate(tick.getDate() + 1)) days.push(new Date(tick))
  const every = Math.max(1, Math.ceil(days.length / (width < 560 ? 4 : 8)))
  return days.filter((_, i) => i % every === 0)
}

function tickLabel(time: Date, spanMs: number) {
  if (spanMs < DAY_MS) return clock(time)
  const day = time.toLocaleDateString([], { month: 'short', day: 'numeric' })
  return spanMs < 2 * DAY_MS ? `${day} ${clock(time)}` : day
}

const DAY_MS = 24 * 3_600_000
const MAX_POINTS = 2000

type Selection = { duration: number; end?: number }

// Fetches the selected timeframe from the server, which averages it down to at most MAX_POINTS
// samples, so any range of the log can be shown without ever downloading the whole file.
function useTimeframe(summary: History | undefined, selection: Selection | undefined, select: (next?: Selection) => void, profile: number) {
  const [loaded, setLoaded] = useState<History>()
  const known = summary !== undefined
  const now_ms = summary?.now_ms ?? 0
  const first_ms = summary?.first_ms ?? 0
  const interval_ms = summary?.interval_ms ?? 60_000
  const span = known ? Math.max(now_ms - first_ms, interval_ms) : DAY_MS
  const minimum = 10 * interval_ms
  const duration = known ? Math.min(Math.max(selection?.duration ?? DAY_MS, minimum), span) : DAY_MS
  // Follow new samples at the live edge; a historical view stays where it was put.
  const live = selection?.end === undefined
  const end = known
    ? live
      ? now_ms
      : Math.max(first_ms + duration, Math.min(selection.end ?? now_ms, now_ms))
    : 0
  const start = end - duration

  useEffect(() => {
    if (!known) return
    const controller = new AbortController()
    // Debounced: dragging across a chart must not send a request per pointer move.
    const timer = window.setTimeout(async () => {
      const url = `/api/history?profile=${profile}&from=${Math.round(start)}&to=${Math.round(end)}&max_points=${MAX_POINTS}`
      try {
        const response = await fetch(url, { signal: controller.signal })
        if (!response.ok) throw new Error(`${url}: HTTP ${response.status}`)
        setLoaded((await response.json()) as History)
      } catch {
        // Keep the samples already drawn; the next change or poll tries again.
      }
    }, 120)
    return () => {
      clearTimeout(timer)
      controller.abort()
    }
  }, [known, start, end, profile])

  if (!known || !loaded) return undefined
  const samples = loaded.samples.filter((s) => s.time_ms >= start && s.time_ms <= end)
  const events = loaded.events.filter((e) => e.time_ms >= start && e.time_ms <= end)
  const step_ms = loaded.step_ms

  function move(nextEnd: number, nextDuration = duration) {
    const kept = Math.min(Math.max(Math.round(nextDuration), minimum), span)
    const bounded = Math.max(first_ms + kept, Math.min(Math.round(nextEnd), now_ms))
    select({ duration: kept, end: bounded >= now_ms - 1 ? undefined : bounded })
  }

  function zoom(factor: number, anchor = live ? 1 : 0.5) {
    const next = Math.min(span, Math.max(minimum, Math.round(duration * factor)))
    move(end + (next - duration) * (1 - anchor), next)
  }

  const showingDay = live && Math.abs(duration - DAY_MS) < 1
  return {
    start, end, duration, interval_ms, step_ms, samples, events, move, zoom,
    reset: () => select(undefined),
    showAll: () => select({ duration: span }),
    // The fetched data does not cover the visible range yet (first load, after panning or zooming).
    pending: loaded.from_ms > start + 1 || loaded.to_ms < end - 1,
    averaged: step_ms > interval_ms,
    full: duration >= span,
    canZoomIn: duration > minimum,
    canGoEarlier: start > first_ms + 1,
    canGoLater: end < now_ms - 1,
    isLast24h: showingDay,
    label: duration >= span ? 'all data' : showingDay ? 'last 24 h' : `${stamp(start)} – ${stamp(end)}`,
  }
}

type Timeframe = NonNullable<ReturnType<typeof useTimeframe>>

function HistoryCharts({ view }: { view?: Timeframe }) {
  return (
    <>
      {view && (
        <div class="timeframe" role="group" aria-label="Chart timeframe">
          <span>
            Drag to pan · Ctrl/⌘ + scroll to zoom
            {view.averaged && ` · averaged over ${Math.round(view.step_ms / 60_000)} min, zoom in for raw readings`}
          </span>
          <div class="time-controls">
            <button disabled={!view.canGoEarlier} onClick={() => view.move(view.end - view.duration / 2)} aria-label="Pan earlier">←</button>
            <button disabled={!view.canGoLater} onClick={() => view.move(view.end + view.duration / 2)} aria-label="Pan later">→</button>
            <button disabled={view.full} onClick={() => view.zoom(2)} aria-label="Zoom out">−</button>
            <button disabled={!view.canZoomIn} onClick={() => view.zoom(0.5)} aria-label="Zoom in">+</button>
            <button disabled={view.isLast24h} onClick={view.reset}>24 h</button>
            <button disabled={view.full} onClick={view.showAll}>All</button>
          </div>
        </div>
      )}
      {METRICS.map((metric) => (
        <HistoryChart key={metric.key} metric={metric} view={view} loading={!view} />
      ))}
    </>
  )
}

function chartFor(metric: Metric, { start, end, step_ms, samples, events }: Timeframe) {
  const values = samples.map(metric.pick)
  const min = values.length ? Math.min(...values) : metric.reference.max
  const max = values.length ? Math.max(...values) : metric.reference.max
  const pad = Math.max((max - min) * 0.15, (metric.minSpan - (max - min)) / 2, 0)
  const { step } = metric
  const dataLo = Math.floor((min - pad) / step) * step
  const dataHi = Math.ceil((max + pad) / step) * step
  const lo = Math.min(dataLo, metric.reference.min ?? metric.reference.max, metric.reference.limit)
  const hi = Math.max(dataHi, lo + step, metric.reference.max, metric.reference.limit)
  const starts = events.map((event) => ({ time: new Date(event.time_ms), kind: event.kind }))
  // Event dots get their own strip below the axis range, so readings never reach them.
  const bottom = starts.length ? lo - (hi - lo) * 0.08 : lo
  const eventY = (lo + bottom) / 2
  const rangePoints = [
    { time: new Date(start), low: metric.reference.min ?? bottom, high: metric.reference.max },
    { time: new Date(end), low: metric.reference.min ?? bottom, high: metric.reference.max },
  ]

  // A null value breaks the line where samples are missing (sensor failures, program restarts).
  const points: Point[] = []
  samples.forEach((s, i) => {
    const previous = samples[i - 1]
    if (previous && s.time_ms - previous.time_ms > step_ms * 2.5) {
      points.push({ time: new Date(previous.time_ms + step_ms), value: null })
    }
    points.push({ time: new Date(s.time_ms), value: metric.pick(s) })
  })
  const last = points[points.length - 1]

  const drawing = defineChart({
    chart: ({ width }) => ({
      marks: [
        decorative(areaY(points, { x: 'time', y1: bottom, y2: 'value', fill: 'url(#fill)', fillOpacity: 1 })),
        decorative(areaY(rangePoints, { x: 'time', y1: 'low', y2: 'high', fill: 'var(--reference-band)', fillOpacity: 1 })),
        decorative(ruleY([metric.reference.limit], { stroke: 'var(--reference-line)', strokeDasharray: '4 4', strokeWidth: 1 })),
        dot(starts, { x: 'time', y: () => eventY, r: 2.5, fill: 'var(--event-dot)' }),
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
                ? {
                    values: end - start < 2 * DAY_MS
                      ? hourTicks(start, end, width < 560 ? 6 : 3)
                      : dayTicks(start, end, width),
                  }
                : { count: width < 560 ? 4 : 8 }),
              format: (time: Date) => tickLabel(time, end - start),
              size: 0,
            },
          },
        },
        y: {
          scale: scaleLinear().domain([bottom, hi]),
          grid: { stroke: 'var(--grid)', strokeOpacity: 1 },
          axis: {
            line: false,
            ticks: {
              // Ticks for the readings' range only; the event strip gets no gridlines.
              values: scaleLinear().domain([lo, hi]).ticks(4),
              size: 0,
              format: (v: number) => String(Number(v.toFixed(metric.digits))),
            },
          },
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
    focus: starts.length ? {
      ...focusNearestX,
      resolve(points, context) {
        const distance = (p: (typeof points)[number]) => Math.hypot(p.x - context.x, p.y - context.y)
        const readings = points.filter((p) => !('kind' in p.datum))
        // An event wins only near its dot and only if no reading is closer to the pointer.
        const event = points
          .filter((p) => 'kind' in p.datum && distance(p) <= 10)
          .sort((a, b) => distance(a) - distance(b))[0]
        return event && !readings.some((p) => distance(p) < distance(event))
          ? [event]
          : focusNearestX.resolve(readings, context)
      },
    } : 'nearest-x',
    maxFocusDistance: Number.POSITIVE_INFINITY,
    cursor: { use: cursorHost, controller: cursor, mode: 'focus', match: 'x' },
    tooltip: {
      use: tooltip,
      placement: ['top', 'right', 'left', 'bottom'],
      content: ([point]) => ({
        title: stamp(point.xValue),
        rows: [
          'kind' in point.datum
            ? { label: 'Event', value: point.datum.kind === 'boot' ? 'Pi boot' : 'Monitor restart', color: 'var(--event-dot)' }
            : { label: metric.label, value: format(point.yValue, metric), color: 'var(--accent)' },
        ],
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
          {!values.length && <p class="empty">{view.pending ? 'Loading…' : description}</p>}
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

function Events({ view }: { view: Timeframe }) {
  const { events, samples, step_ms, label } = view
  return (
    <section class="events">
      <h2>Restarts &amp; power cycles · {label}</h2>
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
                {before && gap > step_ms * 2.5 && (
                  <span class="event-gap">
                    last reading {stamp(before.time_ms)} · no data {span(gap / 1000)}
                  </span>
                )}
                {!before && event.kind === 'boot' && (
                  <span class="event-gap">no earlier reading in this timeframe</span>
                )}
              </li>
            )
          })}
        </ul>
      ) : (
        <p class="empty">None in this timeframe.</p>
      )}
      <p class="event-note">Hover over or tap a gray dot at the bottom of a chart to see the event and local time.</p>
    </section>
  )
}