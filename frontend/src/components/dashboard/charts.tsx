import { useLayoutEffect, useRef, useState, type ReactNode } from 'react'
import type { ChartBucket, GroupedChartData, ProgressChartData } from '@/api/types'
import { cn } from '@/lib/utils'
import {
  GRID,
  MUTED_FILL,
  PROGRESS_COLORS,
  SERIES_COLORS,
  SURFACE,
  TEXT_MUTED,
} from '@/lib/dashboard'

const BAR_ROWS = 12
const PIE_SLICES = 6

function formatNumber(n: number) {
  return n.toLocaleString(undefined, { maximumFractionDigits: n < 10 ? 2 : 1 })
}

function compact(n: number) {
  return n >= 10_000
    ? n.toLocaleString(undefined, { notation: 'compact', maximumFractionDigits: 1 })
    : n.toLocaleString()
}

/** Width of the element, kept up to date. */
function useWidth<T extends HTMLElement>() {
  const ref = useRef<T>(null)
  const [width, setWidth] = useState(0)
  useLayoutEffect(() => {
    if (!ref.current) return
    const observer = new ResizeObserver(([entry]) => setWidth(entry.contentRect.width))
    observer.observe(ref.current)
    return () => observer.disconnect()
  }, [])
  return [ref, width] as const
}

/** Round axis ticks from 0 up to at least `max`. */
function niceTicks(max: number, count = 4): number[] {
  if (max <= 0) return [0, 1]
  const raw = max / count
  const mag = 10 ** Math.floor(Math.log10(raw))
  // Counts are whole numbers: never a step below 1
  const step = Math.max(1, [1, 2, 5, 10].map((m) => m * mag).find((s) => s >= raw) ?? raw)
  const ticks = []
  for (let v = 0; v < max + step * 0.999; v += step) ticks.push(Math.round(v * 1000) / 1000)
  return ticks
}

/** Fold everything past `keep` buckets into one "Other" bucket. Blanks stay last. */
function fold(buckets: ChartBucket[], keep: number, additive: boolean): ChartBucket[] {
  if (buckets.length <= keep || !additive) return buckets.slice(0, additive ? keep : BAR_ROWS)
  const blank = buckets.find((b) => b.key === null)
  const named = buckets.filter((b) => b.key !== null)
  const room = keep - 1 - (blank ? 1 : 0)
  const shown = named.slice(0, room)
  const rest = named.slice(room)
  const other: ChartBucket = {
    key: '__other__',
    label: `Other (${rest.length})`,
    count: rest.reduce((n, b) => n + b.count, 0),
    value: rest.reduce((n, b) => n + b.value, 0),
  }
  return [...shown, other, ...(blank ? [blank] : [])]
}

/** "Other" folds several values together, so it has no single set of records to open. */
function selectable(b: ChartBucket) {
  return b.key !== '__other__'
}

function isMuted(b: ChartBucket) {
  return b.key === null || b.key === '__other__'
}

function Tooltip({ x, y, children }: { x: number; y: number; children: ReactNode }) {
  return (
    <div
      className="pointer-events-none absolute z-10 rounded-md border bg-popover px-2.5 py-1.5 text-xs shadow-lg whitespace-nowrap"
      style={{ left: x, top: y, transform: 'translate(-50%, calc(-100% - 8px))' }}
    >
      {children}
    </div>
  )
}

function measureText(data: GroupedChartData, b: ChartBucket) {
  const value =
    formatNumber(b.value) + (data.unit && data.measure !== 'count' ? ` ${data.unit}` : '')
  if (data.measure === 'count') return `${value} ${b.value === 1 ? 'record' : 'records'}`
  const what = data.measure === 'sum' ? 'Total' : 'Average'
  return `${what} ${data.value_field ?? ''}: ${value} (${b.count} ${b.count === 1 ? 'record' : 'records'})`
}

// ---------------------------------------------------------------- Bar

/** Horizontal bars, one per value, labels on the left and the number at the tip. */
export function BarChart({
  data,
  onSelect,
}: {
  data: GroupedChartData
  /** Open the records behind a bar */
  onSelect?: (bucket: ChartBucket) => void
}) {
  const [ref, width] = useWidth<HTMLDivElement>()
  const [hover, setHover] = useState<number | null>(null)
  const [mouse, setMouse] = useState({ x: 0, y: 0 })
  const rows = fold(data.buckets, BAR_ROWS, data.measure !== 'avg')
  const ROW = 28
  const BAR = 16
  const labelW = Math.min(170, Math.max(90, width * 0.32))
  const valueW = 56
  const plotW = Math.max(40, width - labelW - valueW)
  const max = Math.max(...rows.map((r) => r.value), 0)
  const scale = (v: number) => (max > 0 ? (v / max) * plotW : 0)
  const height = rows.length * ROW

  return (
    <div
      ref={ref}
      className="relative"
      onMouseLeave={() => setHover(null)}
      onMouseMove={(e) => {
        const box = e.currentTarget.getBoundingClientRect()
        setMouse({ x: e.clientX - box.left, y: e.clientY - box.top })
      }}
    >
      {width > 0 && (
        <svg width={width} height={height} role="img" aria-label="Bar chart">
          {rows.map((r, i) => {
            const y = i * ROW
            const w = Math.max(scale(r.value), r.value > 0 ? 2 : 0)
            const radius = Math.min(4, w)
            const by = y + (ROW - BAR) / 2
            return (
              <g
                key={r.key ?? '__blank__'}
                onMouseEnter={() => setHover(i)}
                onClick={() => selectable(r) && onSelect?.(r)}
                style={{ cursor: onSelect && selectable(r) ? 'pointer' : undefined }}
              >
                {/* hit target: the whole row */}
                <rect
                  x={0}
                  y={y}
                  width={width}
                  height={ROW}
                  fill={hover === i ? 'oklch(0.2 0 0)' : 'transparent'}
                  rx={4}
                />
                <text
                  x={labelW - 8}
                  y={y + ROW / 2}
                  dy="0.35em"
                  textAnchor="end"
                  fontSize={12}
                  fill={isMuted(r) ? TEXT_MUTED : 'currentColor'}
                >
                  {r.label.length > 22 ? `${r.label.slice(0, 21)}…` : r.label}
                </text>
                {w > 0 && (
                  <path
                    d={`M${labelW},${by} h${w - radius} a${radius},${radius} 0 0 1 ${radius},${radius} v${BAR - 2 * radius} a${radius},${radius} 0 0 1 -${radius},${radius} h-${w - radius} z`}
                    fill={isMuted(r) ? MUTED_FILL : SERIES_COLORS[0]}
                  />
                )}
                <text
                  x={labelW + w + 6}
                  y={y + ROW / 2}
                  dy="0.35em"
                  fontSize={12}
                  fill={TEXT_MUTED}
                  className="tabular-nums"
                >
                  {formatNumber(r.value)}
                </text>
              </g>
            )
          })}
        </svg>
      )}
      {hover !== null && rows[hover] && (
        <Tooltip x={mouse.x} y={mouse.y - 4}>
          <div className="font-medium">{rows[hover].label}</div>
          <div className="text-muted-foreground">{measureText(data, rows[hover])}</div>
          {onSelect && selectable(rows[hover]) && (
            <div className="text-muted-foreground mt-0.5">Click to see these records</div>
          )}
        </Tooltip>
      )}
      {data.buckets.length > rows.length && data.measure === 'avg' && (
        <p className="text-xs text-muted-foreground mt-1">
          Showing the top {rows.length} of {data.buckets.length}.
        </p>
      )}
    </div>
  )
}

// ---------------------------------------------------------------- Pie

function arc(cx: number, cy: number, r: number, inner: number, a0: number, a1: number) {
  const p = (rad: number, a: number) => [cx + rad * Math.sin(a), cy - rad * Math.cos(a)]
  const large = a1 - a0 > Math.PI ? 1 : 0
  const [x0, y0] = p(r, a0)
  const [x1, y1] = p(r, a1)
  const [x2, y2] = p(inner, a1)
  const [x3, y3] = p(inner, a0)
  return `M${x0},${y0} A${r},${r} 0 ${large} 1 ${x1},${y1} L${x2},${y2} A${inner},${inner} 0 ${large} 0 ${x3},${y3} Z`
}

/** Donut with the total in the middle and a legend carrying each value and share. */
export function PieChart({
  data,
  onSelect,
}: {
  data: GroupedChartData
  /** Open the records behind a slice */
  onSelect?: (bucket: ChartBucket) => void
}) {
  const pick = (b: ChartBucket) => selectable(b) && onSelect?.(b)
  const pointer = (b: ChartBucket) => (onSelect && selectable(b) ? 'pointer' : undefined)
  const [hover, setHover] = useState<number | null>(null)
  const slices = fold(data.buckets, PIE_SLICES + 1, true).filter((s) => s.value > 0)
  const total = slices.reduce((n, s) => n + s.value, 0)
  const SIZE = 168
  const R = SIZE / 2
  const INNER = R * 0.62
  let colorSlot = 0
  const colors = slices.map((s) => (isMuted(s) ? MUTED_FILL : SERIES_COLORS[colorSlot++]))
  let angle = 0
  const arcs = slices.map((s) => {
    const a0 = angle
    angle += total > 0 ? (s.value / total) * Math.PI * 2 : 0
    return [a0, angle] as const
  })
  const pct = (v: number) => (total > 0 ? Math.round((v / total) * 100) : 0)

  return (
    <div className="flex items-center gap-6 flex-wrap" onMouseLeave={() => setHover(null)}>
      <div className="relative shrink-0" style={{ width: SIZE, height: SIZE }}>
        <svg width={SIZE} height={SIZE} role="img" aria-label="Pie chart">
          {slices.length === 1 ? (
            <circle
              cx={R}
              cy={R}
              r={(R + INNER) / 2}
              fill="none"
              stroke={colors[0]}
              strokeWidth={R - INNER}
              onMouseEnter={() => setHover(0)}
              onClick={() => pick(slices[0])}
              style={{ cursor: pointer(slices[0]) }}
            />
          ) : (
            slices.map((s, i) => (
              <path
                key={s.key ?? '__blank__'}
                d={arc(R, R, hover === i ? R : R - 3, INNER, arcs[i][0], arcs[i][1])}
                fill={colors[i]}
                stroke={SURFACE}
                strokeWidth={2}
                strokeLinejoin="round"
                onMouseEnter={() => setHover(i)}
                onClick={() => pick(s)}
                style={{ cursor: pointer(s) }}
              />
            ))
          )}
        </svg>
        <div className="pointer-events-none absolute inset-0 flex flex-col items-center justify-center">
          {hover !== null && slices[hover] ? (
            <>
              <span className="text-xl font-semibold tabular-nums">
                {pct(slices[hover].value)}%
              </span>
              <span className="text-xs text-muted-foreground max-w-[90px] truncate">
                {slices[hover].label}
              </span>
            </>
          ) : (
            <>
              <span className="text-2xl font-semibold tabular-nums">{compact(total)}</span>
              <span className="text-xs text-muted-foreground">
                {data.measure === 'sum' ? `total${data.unit ? ` ${data.unit}` : ''}` : 'records'}
              </span>
            </>
          )}
        </div>
      </div>
      <ul className="text-sm space-y-1 min-w-0 flex-1">
        {slices.map((s, i) => (
          <li
            key={s.key ?? '__blank__'}
            className={cn(
              'flex items-center gap-2 rounded px-1.5 -mx-1.5 py-0.5',
              hover === i && 'bg-accent'
            )}
            onMouseEnter={() => setHover(i)}
            onClick={() => pick(s)}
            style={{ cursor: pointer(s) }}
          >
            <span className="h-2.5 w-2.5 rounded-sm shrink-0" style={{ background: colors[i] }} />
            <span className={cn('truncate', isMuted(s) && 'text-muted-foreground')}>{s.label}</span>
            <span className="ml-auto tabular-nums text-muted-foreground shrink-0">
              {formatNumber(s.value)}
              <span className="inline-block w-11 text-right">{pct(s.value)}%</span>
            </span>
          </li>
        ))}
      </ul>
    </div>
  )
}

// ---------------------------------------------------------------- Line

const dayFormat = new Intl.DateTimeFormat(undefined, { day: 'numeric', month: 'short' })
function formatDay(iso: string) {
  // Plain calendar day: build it in local time so it isn't shifted a day
  const [y, m, d] = iso.split('-').map(Number)
  return dayFormat.format(new Date(y, m - 1, d))
}

/** One line per series over days, with a crosshair tooltip and the latest value at each end. */
export function LineChart({ data }: { data: ProgressChartData }) {
  const [ref, width] = useWidth<HTMLDivElement>()
  const [hover, setHover] = useState<number | null>(null)
  const HEIGHT = 220
  const pad = { top: 12, right: 44, bottom: 24, left: 40 }
  const plotW = Math.max(40, width - pad.left - pad.right)
  const plotH = HEIGHT - pad.top - pad.bottom
  const n = data.dates.length
  const max = Math.max(1, ...data.series.flatMap((s) => s.values))
  const ticks = niceTicks(max)
  const top = ticks[ticks.length - 1]
  const x = (i: number) => pad.left + (n <= 1 ? plotW / 2 : (i / (n - 1)) * plotW)
  const y = (v: number) => pad.top + plotH - (v / top) * plotH
  const xTickEvery = Math.max(1, Math.ceil(n / Math.max(2, Math.floor(plotW / 70))))

  const onMove = (e: React.MouseEvent<SVGRectElement>) => {
    const box = e.currentTarget.getBoundingClientRect()
    const rel = (e.clientX - box.left) / box.width
    setHover(n <= 1 ? 0 : Math.min(n - 1, Math.max(0, Math.round(rel * (n - 1)))))
  }

  if (data.series.every((s) => s.values.every((v) => v === 0))) {
    return (
      <p className="text-sm text-muted-foreground py-6">
        Nothing yet: the lines start when the first record is created.
      </p>
    )
  }

  return (
    <div>
      {data.series.length > 1 && (
        <div className="flex flex-wrap gap-x-4 gap-y-1 text-xs text-muted-foreground mb-2">
          {data.series.map((s) => (
            <span key={s.key} className="flex items-center gap-1.5">
              <span className="h-0.5 w-3 rounded" style={{ background: PROGRESS_COLORS[s.key] }} />
              {s.label}
            </span>
          ))}
        </div>
      )}
      <div ref={ref} className="relative">
        {width > 0 && (
          <svg width={width} height={HEIGHT} role="img" aria-label="Line chart">
            {ticks.map((t) => (
              <g key={t}>
                <line x1={pad.left} x2={pad.left + plotW} y1={y(t)} y2={y(t)} stroke={GRID} />
                <text
                  x={pad.left - 8}
                  y={y(t)}
                  dy="0.35em"
                  textAnchor="end"
                  fontSize={11}
                  fill={TEXT_MUTED}
                >
                  {compact(t)}
                </text>
              </g>
            ))}
            {data.dates.map((d, i) =>
              i % xTickEvery === 0 || i === n - 1
                ? (i === n - 1 || n - 1 - i >= xTickEvery / 2) && (
                    <text
                      key={d}
                      x={x(i)}
                      y={HEIGHT - 6}
                      textAnchor="middle"
                      fontSize={11}
                      fill={TEXT_MUTED}
                    >
                      {formatDay(d)}
                    </text>
                  )
                : null
            )}
            {hover !== null && (
              <line
                x1={x(hover)}
                x2={x(hover)}
                y1={pad.top}
                y2={pad.top + plotH}
                stroke={TEXT_MUTED}
                strokeWidth={1}
              />
            )}
            {data.series.map((s) => {
              const color = PROGRESS_COLORS[s.key]
              const last = s.values.length - 1
              const points = s.values.map((v, i) => `${x(i)},${y(v)}`).join(' ')
              return (
                <g key={s.key}>
                  {n > 1 && (
                    <polyline
                      points={points}
                      fill="none"
                      stroke={color}
                      strokeWidth={2}
                      strokeLinejoin="round"
                      strokeLinecap="round"
                    />
                  )}
                  <circle
                    cx={x(hover ?? last)}
                    cy={y(s.values[hover ?? last] ?? 0)}
                    r={4}
                    fill={color}
                    stroke={SURFACE}
                    strokeWidth={2}
                  />
                  {hover === null && (
                    <text
                      x={x(last) + 8}
                      y={y(s.values[last] ?? 0)}
                      dy="0.35em"
                      fontSize={11}
                      fill={TEXT_MUTED}
                      className="tabular-nums"
                    >
                      {compact(s.values[last] ?? 0)}
                    </text>
                  )}
                </g>
              )
            })}
            {/* hit target over the whole plot */}
            <rect
              x={pad.left - 8}
              y={0}
              width={plotW + 16}
              height={HEIGHT}
              fill="transparent"
              onMouseMove={onMove}
              onMouseLeave={() => setHover(null)}
            />
          </svg>
        )}
        {hover !== null && data.dates[hover] && (
          <Tooltip x={x(hover)} y={pad.top + 4}>
            <div className="font-medium mb-0.5">
              {formatDay(data.dates[hover])}
              {data.cumulative ? ' (running total)' : ''}
            </div>
            {data.series.map((s) => (
              <div key={s.key} className="flex items-center gap-1.5">
                <span
                  className="h-0.5 w-3 rounded"
                  style={{ background: PROGRESS_COLORS[s.key] }}
                />
                <span className="text-muted-foreground">{s.label}</span>
                <span className="ml-auto pl-3 tabular-nums">{s.values[hover]}</span>
              </div>
            ))}
          </Tooltip>
        )}
      </div>
    </div>
  )
}

// ---------------------------------------------------------------- Table view

/** The same numbers as a table, for reading exact values or without colour. */
export function GroupedTable({ data, groupLabel }: { data: GroupedChartData; groupLabel: string }) {
  const valueLabel =
    data.measure === 'count'
      ? 'Records'
      : `${data.measure === 'sum' ? 'Total' : 'Average'} ${data.value_field ?? ''}${data.unit ? ` (${data.unit})` : ''}`
  return (
    <div className="max-h-64 overflow-auto">
      <table className="w-full text-sm">
        <thead className="text-xs text-muted-foreground sticky top-0 bg-card">
          <tr>
            <th className="text-left font-medium py-1">{groupLabel}</th>
            <th className="text-right font-medium py-1">{valueLabel}</th>
            {data.measure !== 'count' && <th className="text-right font-medium py-1">Records</th>}
          </tr>
        </thead>
        <tbody>
          {data.buckets.map((b) => (
            <tr key={b.key ?? '__blank__'} className="border-t">
              <td className={cn('py-1', b.key === null && 'text-muted-foreground')}>{b.label}</td>
              <td className="py-1 text-right tabular-nums">{formatNumber(b.value)}</td>
              {data.measure !== 'count' && (
                <td className="py-1 text-right tabular-nums">{b.count}</td>
              )}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  )
}

export function ProgressTable({ data }: { data: ProgressChartData }) {
  return (
    <div className="max-h-64 overflow-auto">
      <table className="w-full text-sm">
        <thead className="text-xs text-muted-foreground sticky top-0 bg-card">
          <tr>
            <th className="text-left font-medium py-1">Day</th>
            {data.series.map((s) => (
              <th key={s.key} className="text-right font-medium py-1">
                {s.label}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {data.dates
            .map((d, i) => ({ d, i }))
            .reverse()
            .map(({ d, i }) => (
              <tr key={d} className="border-t">
                <td className="py-1">{formatDay(d)}</td>
                {data.series.map((s) => (
                  <td key={s.key} className="py-1 text-right tabular-nums">
                    {s.values[i]}
                  </td>
                ))}
              </tr>
            ))}
        </tbody>
      </table>
    </div>
  )
}
