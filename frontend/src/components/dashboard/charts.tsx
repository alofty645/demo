import { useMemo } from 'react'
import type {
  ChartBucket,
  GroupedChartData,
  KpiChartData,
  ProgressChartData,
  ScatterChartData,
  ScatterPoint,
} from '@/api/types'
import { cn } from '@/lib/utils'
import {
  HEX,
  OTHER_KEY,
  PROGRESS_COLORS,
  SERIES_COLORS,
  formatDate,
  formatNumber,
  measureName,
  seriesColor,
} from '@/lib/dashboard'
import { AXIS } from '@/lib/chartTheme'
import { EChart, type ChartClick } from './EChart'

/** Horizontal bars show at most this many rows; the rest fold into "Other". */
const BAR_ROWS = 15
const PIE_SLICES = 6

/** A click on one bar, slice, stacked part or point. `part` is the series index when split. */
export interface BucketClick {
  bucket: ChartBucket
  part: number | null
  x: number
  y: number
}

function compact(n: number) {
  return Math.abs(n) >= 10_000
    ? n.toLocaleString(undefined, { notation: 'compact', maximumFractionDigits: 1 })
    : formatNumber(n)
}

function withUnit(data: { unit: string | null; measure: string }, v: number | null) {
  if (v === null) return '–'
  return formatNumber(v) + (data.unit && data.measure !== 'count' ? ` ${data.unit}` : '')
}

function recordsText(n: number) {
  return `${n.toLocaleString()} ${n === 1 ? 'record' : 'records'}`
}

/** Totals add up, so buckets past `keep` can fold into one "Other". */
function additive(data: GroupedChartData) {
  return data.measure === 'count' || data.measure === 'sum'
}

/**
 * Keep the first `keep` buckets. Counts and totals fold the rest into
 * "Other (n)"; other measures just show the first ones. Blanks stay last.
 */
function fold(data: GroupedChartData, keep: number): { rows: ChartBucket[]; hidden: number } {
  const buckets = data.buckets
  if (buckets.length <= keep) return { rows: buckets, hidden: 0 }
  const blank = buckets.find((b) => b.key === null)
  const named = buckets.filter((b) => b.key !== null)
  const room = keep - 1 - (blank ? 1 : 0)
  if (!additive(data)) {
    return {
      rows: [...named.slice(0, room + 1), ...(blank ? [blank] : [])],
      hidden: named.length - room - 1,
    }
  }
  const rest = named.slice(room)
  const sum = (f: (b: ChartBucket) => number | null) => rest.reduce((n, b) => n + (f(b) ?? 0), 0)
  const other: ChartBucket = {
    key: OTHER_KEY,
    label: `Other (${rest.length})`,
    count: sum((b) => b.count),
    value: sum((b) => b.value),
    parts: rest[0]?.parts?.map((_, i) => ({
      count: sum((b) => b.parts?.[i]?.count ?? 0),
      value: sum((b) => b.parts?.[i]?.value ?? 0),
    })),
  }
  return { rows: [...named.slice(0, room), other, ...(blank ? [blank] : [])], hidden: 0 }
}

function tooltipRow(color: string | null, name: string, value: string) {
  const swatch = color
    ? `<span style="display:inline-block;width:8px;height:8px;border-radius:2px;background:${color};margin-right:6px"></span>`
    : ''
  return `<div style="display:flex;justify-content:space-between;gap:16px"><span>${swatch}${escape(name)}</span><b style="font-variant-numeric:tabular-nums">${escape(value)}</b></div>`
}

function escape(s: string) {
  return s.replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`)
}

function bucketTooltip(data: GroupedChartData, b: ChartBucket, part: number | null) {
  const head = `<div style="margin-bottom:4px;color:${HEX.muted}">${escape(b.label)}</div>`
  const name = measureName(data.measure, data.value_field)
  if (part !== null && data.series && b.parts) {
    const s = data.series[part]
    const p = b.parts[part]
    return (
      head +
      tooltipRow(seriesColor(part, s.key), s.label, withUnit(data, p.value)) +
      (data.measure !== 'count' ? tooltipRow(null, 'Records', p.count.toLocaleString()) : '') +
      tooltipRow(
        null,
        `All ${data.split?.name.toLowerCase() ?? ''}`.trim(),
        withUnit(data, b.value)
      )
    )
  }
  return (
    head +
    tooltipRow(null, name, withUnit(data, b.value)) +
    (data.measure !== 'count' ? tooltipRow(null, 'Records', b.count.toLocaleString()) : '')
  )
}

function selectable(b: ChartBucket, part: number | null, data: GroupedChartData) {
  if (b.key === OTHER_KEY) return false
  return part === null || data.series?.[part]?.key !== OTHER_KEY
}

// ---------------------------------------------------------------- Bar

/**
 * Bars per bucket: horizontal rows for categories, upright columns along
 * time for dates. A split stacks one segment per series.
 */
export function BarChart({
  data,
  onSelect,
}: {
  data: GroupedChartData
  onSelect?: (click: BucketClick) => void
}) {
  const byDate = data.group.kind === 'date'
  const { rows, hidden } = useMemo(
    () => (byDate ? { rows: data.buckets, hidden: 0 } : fold(data, BAR_ROWS)),
    [data, byDate]
  )
  const split = !!data.series
  const stack = split && additive(data)
  const height = byDate ? 260 : Math.max(120, rows.length * 28 + (split ? 36 : 12))

  const option = useMemo(() => {
    const category = {
      type: 'category' as const,
      data: rows.map((r) => r.label),
      ...AXIS,
      axisLabel: {
        ...AXIS.axisLabel,
        color: HEX.muted,
        width: byDate ? undefined : 130,
        overflow: 'truncate' as const,
      },
      inverse: !byDate,
    }
    const valueAxis = {
      type: 'value' as const,
      ...AXIS,
      axisLabel: { ...AXIS.axisLabel, formatter: (v: number) => compact(v) },
    }
    const radius = byDate ? [4, 4, 0, 0] : [0, 4, 4, 0]
    const series = split
      ? data.series!.map((s, i) => ({
          type: 'bar' as const,
          name: s.label,
          stack: stack ? 'total' : undefined,
          barMaxWidth: byDate ? 32 : 16,
          itemStyle: {
            color: seriesColor(i, s.key),
            borderColor: HEX.surface,
            borderWidth: stack ? 1 : 0,
            borderRadius: stack ? 0 : radius,
          },
          emphasis: { focus: 'series' as const },
          data: rows.map((r) => r.parts?.[i]?.value ?? 0),
        }))
      : [
          {
            type: 'bar' as const,
            name: measureName(data.measure, data.value_field),
            barMaxWidth: byDate ? 32 : 16,
            itemStyle: { borderRadius: radius },
            label: {
              show: !byDate,
              position: 'right' as const,
              color: HEX.muted,
              fontSize: 11,
              formatter: (p: { value: number }) => compact(p.value),
            },
            data: rows.map((r) => ({
              value: r.value ?? 0,
              itemStyle: {
                color:
                  r.key === null || r.key === OTHER_KEY ? seriesColor(0, null) : SERIES_COLORS[0],
              },
            })),
          },
        ]
    return {
      grid: {
        left: 8,
        right: byDate ? 8 : 48,
        top: split ? 32 : 8,
        bottom: 4,
        containLabel: true,
      },
      legend: split ? { show: true } : { show: false },
      tooltip: {
        trigger: 'item' as const,
        formatter: (p: { dataIndex: number; seriesIndex: number }) =>
          bucketTooltip(data, rows[p.dataIndex], split ? p.seriesIndex : null),
      },
      xAxis: byDate ? category : valueAxis,
      yAxis: byDate ? valueAxis : category,
      dataZoom: byDate && rows.length > 40 ? [{ type: 'inside' as const }] : undefined,
      series,
    }
  }, [data, rows, split, stack, byDate])

  return (
    <div>
      <EChart
        option={option}
        height={height}
        label={`Bar chart of ${measureName(data.measure, data.value_field).toLowerCase()} by ${data.group.name.toLowerCase()}`}
        onClick={
          onSelect &&
          ((c: ChartClick) => {
            const part = split ? c.seriesIndex : null
            const bucket = rows[c.dataIndex]
            if (bucket && selectable(bucket, part, data)) onSelect({ bucket, part, x: c.x, y: c.y })
          })
        }
      />
      {hidden > 0 && (
        <p className="text-xs text-muted-foreground mt-1">
          Showing the top {rows.length} of {data.buckets.length}. The table view lists them all.
        </p>
      )}
    </div>
  )
}

// ---------------------------------------------------------------- Pie

/** A donut of the biggest slices; the rest fold into "Other". */
export function PieChart({
  data,
  onSelect,
}: {
  data: GroupedChartData
  onSelect?: (click: BucketClick) => void
}) {
  const { rows } = useMemo(() => fold(data, PIE_SLICES), [data])
  const total = rows.reduce((n, r) => n + (r.value ?? 0), 0)
  const option = useMemo(
    () => ({
      legend: {
        show: true,
        orient: 'vertical' as const,
        left: '62%',
        top: 'middle' as const,
        formatter: (name: string) => {
          const r = rows.find((b) => b.label === name)
          const pct = r && total > 0 ? Math.round(((r.value ?? 0) / total) * 100) : 0
          return `${name}  ${pct}%`
        },
      },
      tooltip: {
        trigger: 'item' as const,
        formatter: (p: { dataIndex: number; percent: number }) =>
          bucketTooltip(data, rows[p.dataIndex], null) +
          tooltipRow(null, 'Share', `${Math.round(p.percent)}%`),
      },
      series: [
        {
          type: 'pie' as const,
          radius: ['52%', '80%'],
          center: ['32%', '50%'],
          padAngle: 1,
          itemStyle: { borderColor: HEX.surface, borderWidth: 2, borderRadius: 4 },
          label: { show: false },
          emphasis: { scale: true, scaleSize: 4 },
          data: rows.map((r, i) => ({
            name: r.label,
            value: r.value ?? 0,
            itemStyle: { color: seriesColor(i, r.key) },
          })),
        },
      ],
    }),
    [data, rows, total]
  )
  return (
    <EChart
      option={option}
      height={220}
      label={`Pie chart of ${measureName(data.measure, data.value_field).toLowerCase()} by ${data.group.name.toLowerCase()}`}
      onClick={
        onSelect &&
        ((c: ChartClick) => {
          const bucket = rows[c.dataIndex]
          if (bucket && selectable(bucket, null, data))
            onSelect({ bucket, part: null, x: c.x, y: c.y })
        })
      }
    />
  )
}

// ---------------------------------------------------------------- Trend

/** Lines along a date column, one per series; optionally a running total. */
export function TrendChart({
  data,
  cumulative,
  onSelect,
}: {
  data: GroupedChartData
  cumulative: boolean
  onSelect?: (click: BucketClick) => void
}) {
  const rows = useMemo(() => data.buckets.filter((b) => b.key !== null), [data])
  const undated = data.buckets.find((b) => b.key === null)?.count ?? 0
  const split = !!data.series
  const option = useMemo(() => {
    const running = (values: (number | null)[]) => {
      if (!cumulative) return values
      let n = 0
      return values.map((v) => (n += v ?? 0))
    }
    const lines = split
      ? data.series!.map((s, i) => ({
          name: s.label,
          color: seriesColor(i, s.key),
          values: running(rows.map((r) => r.parts?.[i]?.value ?? (additive(data) ? 0 : null))),
        }))
      : [
          {
            name: measureName(data.measure, data.value_field),
            color: SERIES_COLORS[0],
            values: running(rows.map((r) => r.value ?? (additive(data) ? 0 : null))),
          },
        ]
    return {
      grid: { left: 8, right: 16, top: split ? 32 : 12, bottom: 4, containLabel: true },
      legend: split ? { show: true } : { show: false },
      tooltip: {
        trigger: 'axis' as const,
        axisPointer: {
          type: 'line' as const,
          lineStyle: { color: HEX.muted, type: 'dashed' as const },
        },
        formatter: (ps: { dataIndex: number; seriesIndex: number }[]) => {
          const i = ps[0]?.dataIndex ?? 0
          return (
            `<div style="margin-bottom:4px;color:${HEX.muted}">${escape(rows[i]?.label ?? '')}${cumulative ? ' (so far)' : ''}</div>` +
            ps
              .map((p) =>
                tooltipRow(
                  lines[p.seriesIndex].color,
                  lines[p.seriesIndex].name,
                  withUnit(data, lines[p.seriesIndex].values[i])
                )
              )
              .join('')
          )
        },
      },
      xAxis: {
        type: 'category' as const,
        data: rows.map((r) => r.label),
        boundaryGap: false,
        ...AXIS,
      },
      yAxis: {
        type: 'value' as const,
        ...AXIS,
        axisLabel: { ...AXIS.axisLabel, formatter: (v: number) => compact(v) },
      },
      series: lines.map((l) => ({
        type: 'line' as const,
        name: l.name,
        data: l.values,
        color: l.color,
        lineStyle: { width: 2 },
        symbol: 'circle',
        symbolSize: 8,
        showSymbol: rows.length <= 24,
        connectNulls: false,
        areaStyle: lines.length === 1 ? { opacity: 0.12 } : undefined,
        emphasis: { focus: 'series' as const },
      })),
    }
  }, [data, rows, split, cumulative])
  return (
    <div>
      <EChart
        option={option}
        height={260}
        label={`Trend of ${measureName(data.measure, data.value_field).toLowerCase()} by ${data.group.name.toLowerCase()}`}
        onClick={
          onSelect &&
          ((c: ChartClick) => {
            const part = split ? c.seriesIndex : null
            const bucket = rows[c.dataIndex]
            if (bucket && selectable(bucket, part, data)) onSelect({ bucket, part, x: c.x, y: c.y })
          })
        }
      />
      {undated > 0 && (
        <p className="text-xs text-muted-foreground mt-1">
          {recordsText(undated)} with no {data.group.name.toLowerCase()} left out.
        </p>
      )}
    </div>
  )
}

// ---------------------------------------------------------------- Progress (audit log)

export function LineChart({ data }: { data: ProgressChartData }) {
  const option = useMemo(
    () => ({
      grid: { left: 8, right: 16, top: 32, bottom: 4, containLabel: true },
      legend: { show: data.series.length > 1 },
      tooltip: {
        trigger: 'axis' as const,
        axisPointer: {
          type: 'line' as const,
          lineStyle: { color: HEX.muted, type: 'dashed' as const },
        },
        formatter: (ps: { dataIndex: number; seriesIndex: number }[]) => {
          const i = ps[0]?.dataIndex ?? 0
          return (
            `<div style="margin-bottom:4px;color:${HEX.muted}">${formatDate(data.dates[i])}</div>` +
            ps
              .map((p) => {
                const s = data.series[p.seriesIndex]
                return tooltipRow(PROGRESS_COLORS[s.key], s.label, s.values[i].toLocaleString())
              })
              .join('')
          )
        },
      },
      xAxis: {
        type: 'category' as const,
        data: data.dates.map(formatDate),
        boundaryGap: false,
        ...AXIS,
      },
      yAxis: {
        type: 'value' as const,
        minInterval: 1,
        ...AXIS,
        axisLabel: { ...AXIS.axisLabel, formatter: (v: number) => compact(v) },
      },
      series: data.series.map((s) => ({
        type: 'line' as const,
        name: s.label,
        data: s.values,
        color: PROGRESS_COLORS[s.key],
        lineStyle: { width: 2 },
        symbol: 'circle',
        symbolSize: 8,
        showSymbol: data.dates.length <= 14,
        step: data.cumulative ? ('end' as const) : undefined,
        emphasis: { focus: 'series' as const },
      })),
    }),
    [data]
  )
  return (
    <EChart
      option={option}
      height={240}
      label="Records created, submitted and released over time"
    />
  )
}

// ---------------------------------------------------------------- Scatter

export function ScatterChart({
  data,
  onSelect,
}: {
  data: ScatterChartData
  onSelect?: (point: ScatterPoint) => void
}) {
  const groups = useMemo(() => data.series ?? [{ key: null, label: 'Records' }], [data])
  const option = useMemo(() => {
    const axis = (a: ScatterChartData['x']) => ({
      type: a.kind === 'date' ? ('time' as const) : ('value' as const),
      name: a.unit ? `${a.name} (${a.unit})` : a.name,
      nameLocation: 'middle' as const,
      nameGap: 28,
      nameTextStyle: { color: HEX.muted },
      scale: true,
      ...AXIS,
      axisLabel: {
        ...AXIS.axisLabel,
        formatter:
          a.kind === 'date'
            ? (v: number) =>
                new Date(v).toLocaleDateString(undefined, { day: 'numeric', month: 'short' })
            : (v: number) => compact(v),
      },
    })
    const fmt = (a: ScatterChartData['x'], v: number | string) =>
      typeof v === 'string' ? formatDate(v) : formatNumber(v) + (a.unit ? ` ${a.unit}` : '')
    return {
      grid: { left: 16, right: 16, top: data.series ? 32 : 12, bottom: 28, containLabel: true },
      legend: data.series ? { show: true } : { show: false },
      tooltip: {
        trigger: 'item' as const,
        formatter: (p: { data: { point: ScatterPoint } }) => {
          const pt = p.data.point
          return (
            `<div style="margin-bottom:4px"><b>${escape(pt.code)}</b> <span style="color:${HEX.muted}">${escape(pt.label === pt.code ? '' : pt.label)}</span></div>` +
            tooltipRow(null, data.x.name, fmt(data.x, pt.x)) +
            tooltipRow(null, data.y.name, fmt(data.y, pt.y))
          )
        },
      },
      xAxis: axis(data.x),
      yAxis: { ...axis(data.y), nameLocation: 'end' as const, nameGap: 8 },
      series: groups.map((g, i) => ({
        type: 'scatter' as const,
        name: g.label,
        symbolSize: 9,
        itemStyle: {
          color: data.series ? seriesColor(i, g.key) : SERIES_COLORS[0],
          borderColor: HEX.surface,
          borderWidth: 1.5,
          opacity: 0.9,
        },
        data: data.points
          .filter((p) => !data.series || p.group === g.key)
          .map((p) => ({ value: [p.x, p.y], point: p })),
      })),
    }
  }, [data, groups])

  const seriesPoints = useMemo(
    () => groups.map((g) => data.points.filter((p) => !data.series || p.group === g.key)),
    [groups, data]
  )
  return (
    <div>
      <EChart
        option={option}
        height={280}
        label={`Scatter of ${data.y.name} against ${data.x.name}`}
        onClick={
          onSelect &&
          ((c: ChartClick) => {
            const p = seriesPoints[c.seriesIndex]?.[c.dataIndex]
            if (p) onSelect(p)
          })
        }
      />
      <p className="text-xs text-muted-foreground mt-1">
        {data.plotted.toLocaleString()} of {recordsText(data.records)} have both values
        {data.truncated ? `; the first ${data.points.length.toLocaleString()} are drawn` : ''}.
      </p>
    </div>
  )
}

// ---------------------------------------------------------------- KPI

export function KpiTile({ data }: { data: KpiChartData }) {
  const value = data.value
  return (
    <div className="pt-1">
      <div className="text-4xl font-semibold tabular-nums tracking-tight">
        {value === null ? '–' : compact(value)}
        {value !== null && data.unit && data.measure !== 'count' && (
          <span className="text-lg text-muted-foreground font-normal ml-1.5">{data.unit}</span>
        )}
      </div>
      <div className="text-xs text-muted-foreground mt-1">
        {measureName(data.measure, data.value_field)}
        {data.measure !== 'count' && ` across ${recordsText(data.records)}`}
      </div>
    </div>
  )
}

// ---------------------------------------------------------------- Tables

/**
 * The numbers as a table: one row per bucket and, when split, one column per
 * series with a total. `heat` shades cells by value (a highlight table).
 */
export function PivotTable({
  data,
  heat = false,
  onSelect,
}: {
  data: GroupedChartData
  heat?: boolean
  onSelect?: (click: BucketClick) => void
}) {
  const series = data.series ?? []
  const values = data.buckets.flatMap((b) =>
    series.length ? (b.parts ?? []).map((p) => p.value ?? 0) : [b.value ?? 0]
  )
  const max = Math.max(0, ...values)
  const shade = (v: number | null) =>
    heat && v !== null && max > 0
      ? {
          background: `color-mix(in oklab, ${SERIES_COLORS[0]} ${Math.round((v / max) * 55)}%, transparent)`,
        }
      : undefined
  const total = additive(data)
    ? {
        value: data.buckets.reduce((n, b) => n + (b.value ?? 0), 0),
        parts: series.map((_, i) =>
          data.buckets.reduce((n, b) => n + (b.parts?.[i]?.value ?? 0), 0)
        ),
      }
    : null
  const cell = (b: ChartBucket, part: number | null, v: number | null, e: React.MouseEvent) => {
    if (!onSelect || !selectable(b, part, data) || v === null) return
    const box = (
      e.currentTarget.closest('[data-chart-box]') as HTMLElement | null
    )?.getBoundingClientRect()
    onSelect({
      bucket: b,
      part,
      x: box ? e.clientX - box.left : 0,
      y: box ? e.clientY - box.top : 0,
    })
  }
  const clickable = onSelect
    ? 'cursor-pointer hover:outline hover:outline-1 hover:outline-foreground/40'
    : ''

  return (
    <div className="max-h-80 overflow-auto">
      <table className="w-full text-sm">
        <thead className="text-xs text-muted-foreground sticky top-0 bg-card z-10">
          <tr>
            <th className="text-left font-medium py-1.5 pr-2">{data.group.name}</th>
            {series.map((s, i) => (
              <th
                key={s.key ?? '__blank__'}
                className="text-right font-medium py-1.5 px-2 whitespace-nowrap"
              >
                <span
                  className="inline-block h-2 w-2 rounded-sm mr-1.5 align-middle"
                  style={{ background: seriesColor(i, s.key) }}
                />
                {s.label}
              </th>
            ))}
            <th className="text-right font-medium py-1.5 pl-2 whitespace-nowrap">
              {series.length ? 'All' : measureName(data.measure, data.value_field)}
              {data.unit && data.measure !== 'count' ? ` (${data.unit})` : ''}
            </th>
            {data.measure !== 'count' && !series.length && (
              <th className="text-right font-medium py-1.5 pl-2">Records</th>
            )}
          </tr>
        </thead>
        <tbody>
          {data.buckets.map((b) => (
            <tr key={b.key ?? '__blank__'} className="border-t">
              <td className={cn('py-1 pr-2', b.key === null && 'text-muted-foreground')}>
                {b.label}
              </td>
              {series.map((s, i) => {
                const v = b.parts?.[i]?.value ?? null
                return (
                  <td
                    key={s.key ?? '__blank__'}
                    className={cn(
                      'py-1 px-2 text-right tabular-nums rounded-sm',
                      v !== null && clickable
                    )}
                    style={shade(v)}
                    onClick={(e) => cell(b, i, v, e)}
                  >
                    {v === null || (v === 0 && b.parts?.[i]?.count === 0) ? (
                      <span className="text-muted-foreground/50">–</span>
                    ) : (
                      formatNumber(v)
                    )}
                  </td>
                )
              })}
              <td
                className={cn(
                  'py-1 pl-2 text-right tabular-nums font-medium rounded-sm',
                  clickable
                )}
                style={series.length ? undefined : shade(b.value)}
                onClick={(e) => cell(b, null, b.value, e)}
              >
                {b.value === null ? '–' : formatNumber(b.value)}
              </td>
              {data.measure !== 'count' && !series.length && (
                <td className="py-1 pl-2 text-right tabular-nums text-muted-foreground">
                  {b.count}
                </td>
              )}
            </tr>
          ))}
        </tbody>
        {total && data.buckets.length > 1 && (
          <tfoot className="text-muted-foreground">
            <tr className="border-t border-foreground/20">
              <td className="py-1 pr-2">Total</td>
              {total.parts.map((v, i) => (
                <td key={i} className="py-1 px-2 text-right tabular-nums">
                  {formatNumber(v)}
                </td>
              ))}
              <td className="py-1 pl-2 text-right tabular-nums">{formatNumber(total.value)}</td>
              {data.measure !== 'count' && !series.length && <td />}
            </tr>
          </tfoot>
        )}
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
                <td className="py-1">{formatDate(d)}</td>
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

export function ScatterTable({ data }: { data: ScatterChartData }) {
  const fmt = (v: number | string) => (typeof v === 'string' ? formatDate(v) : formatNumber(v))
  return (
    <div className="max-h-64 overflow-auto">
      <table className="w-full text-sm">
        <thead className="text-xs text-muted-foreground sticky top-0 bg-card">
          <tr>
            <th className="text-left font-medium py-1">Record</th>
            <th className="text-right font-medium py-1">{data.x.name}</th>
            <th className="text-right font-medium py-1">{data.y.name}</th>
            {data.color && <th className="text-right font-medium py-1">{data.color}</th>}
          </tr>
        </thead>
        <tbody>
          {data.points.map((p) => (
            <tr key={p.id} className="border-t">
              <td className="py-1">
                {p.code}
                {p.label !== p.code && <span className="text-muted-foreground"> {p.label}</span>}
              </td>
              <td className="py-1 text-right tabular-nums">{fmt(p.x)}</td>
              <td className="py-1 text-right tabular-nums">{fmt(p.y)}</td>
              {data.color && (
                <td className="py-1 text-right">
                  {data.series?.find((s) => s.key === p.group)?.label ?? '(blank)'}
                </td>
              )}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  )
}
