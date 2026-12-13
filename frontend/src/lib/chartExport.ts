import type {
  NoteData,
  ChartData,
  ChartKind,
  GroupedChartData,
  KpiChartData,
  ProgressChartData,
  ScatterChartData,
} from '@/api/types'

/** A file name from a chart title: letters, digits and dashes. */
export function fileName(title: string, ext: string) {
  const base =
    title
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, '-')
      .replace(/^-|-$/g, '')
      .slice(0, 80) || 'chart'
  return `${base}.${ext}`
}

/** One CSV cell: quoted when needed, spreadsheet formulas neutralised. */
export function cell(v: unknown): string {
  if (v == null) return ''
  const s = String(v)
  // Quote anything with separators; neutralise spreadsheet formulas
  // (a plain negative number stays a number; "-1+2" is a formula and is not)
  const safe = /^[=+\-@\t\r]/.test(s) && !/^-?\d+(\.\d+)?(e[+-]?\d+)?$/i.test(s) ? `'${s}` : s
  return /[",\n\r]/.test(safe) ? `"${safe.replace(/"/g, '""')}"` : safe
}

function toCsv(rows: unknown[][]): string {
  // BOM so Excel reads UTF-8 (e.g. £, ü) correctly
  return '﻿' + rows.map((r) => r.map(cell).join(',')).join('\r\n') + '\r\n'
}

function measureHeader(d: { measure: string; value_field: string | null; unit: string | null }) {
  const what = d.measure === 'count' ? 'Records' : `${d.measure} of ${d.value_field ?? 'value'}`
  return d.unit ? `${what} (${d.unit})` : what
}

/** The numbers behind a chart as CSV, or null when there are none. */
export function chartCsv(kind: ChartKind, data: ChartData): string | null {
  if ('problem' in data) return null
  if (kind === 'line') {
    const d = data as ProgressChartData
    return toCsv([
      ['Date', ...d.series.map((s) => s.label)],
      ...d.dates.map((date, i) => [date, ...d.series.map((s) => s.values[i])]),
    ])
  }
  if (kind === 'scatter') {
    const d = data as ScatterChartData
    const head = ['ID', 'Name', d.x.name, d.y.name]
    if (d.color) head.push(d.color)
    return toCsv([
      head,
      ...d.points.map((p) => {
        const row: unknown[] = [p.code, p.label, p.x, p.y]
        if (d.color) row.push(d.series?.find((s) => s.key === p.group)?.label ?? p.group ?? '')
        return row
      }),
    ])
  }
  if (kind === 'note') {
    const d = data as NoteData
    return toCsv([
      ['Value', 'Shown', 'Number', 'Records'],
      ...Object.entries(d.values).map(([name, v]) =>
        'problem' in v ? [name, v.problem, '', ''] : [name, v.display, v.value, v.records]
      ),
    ])
  }
  if (kind === 'kpi') {
    const d = data as KpiChartData
    return toCsv([
      [measureHeader(d), 'Records'],
      [d.value, d.records],
    ])
  }
  const d = data as GroupedChartData
  const usesValue = d.measure !== 'count'
  if (d.split && d.series) {
    return toCsv([
      [d.group.name, ...d.series.map((s) => s.label), 'Total'],
      ...d.buckets.map((b) => [
        b.label,
        ...(b.parts ?? []).map((p) => (usesValue ? p.value : p.count)),
        usesValue ? b.value : b.count,
      ]),
    ])
  }
  return toCsv([
    usesValue ? [d.group.name, measureHeader(d), 'Records'] : [d.group.name, 'Records'],
    ...d.buckets.map((b) => (usesValue ? [b.label, b.value, b.count] : [b.label, b.count])),
  ])
}

export function download(blob: Blob, name: string) {
  const url = URL.createObjectURL(blob)
  const a = document.createElement('a')
  a.href = url
  a.download = name
  document.body.appendChild(a)
  a.click()
  a.remove()
  setTimeout(() => URL.revokeObjectURL(url), 1000)
}

export function downloadCsv(csv: string, name: string) {
  download(new Blob([csv], { type: 'text/csv;charset=utf-8' }), name)
}

/**
 * The chart's drawing (ECharts' SVG) as a PNG at 2x, on the card's own
 * background, with the title on top. Resolves false when there is no drawing
 * (pivot tables, single numbers).
 */
export async function downloadChartPng(box: HTMLElement, title: string): Promise<boolean> {
  const svg = box.querySelector('[_echarts_instance_] svg')
  if (!svg) return false
  const { width, height } = svg.getBoundingClientRect()
  if (!width || !height) return false

  const style = getComputedStyle(box.closest('[data-chart-card]') ?? box)
  const background = style.backgroundColor || '#0a0a0a'
  const ink = style.color || '#fafafa'
  const clone = svg.cloneNode(true) as SVGSVGElement
  clone.setAttribute('xmlns', 'http://www.w3.org/2000/svg')
  clone.setAttribute('width', String(width))
  clone.setAttribute('height', String(height))
  const source = new XMLSerializer().serializeToString(clone)
  const url = URL.createObjectURL(new Blob([source], { type: 'image/svg+xml;charset=utf-8' }))

  try {
    const img = new Image()
    await new Promise<void>((resolve, reject) => {
      img.onload = () => resolve()
      img.onerror = () => reject(new Error('Could not draw the chart'))
      img.src = url
    })
    const scale = 2
    const pad = 16
    const titleH = 32
    const canvas = document.createElement('canvas')
    canvas.width = (width + pad * 2) * scale
    canvas.height = (height + pad * 2 + titleH) * scale
    const ctx = canvas.getContext('2d')
    if (!ctx) return false
    ctx.scale(scale, scale)
    ctx.fillStyle = background
    ctx.fillRect(0, 0, width + pad * 2, height + pad * 2 + titleH)
    ctx.fillStyle = ink
    ctx.font = '600 15px ui-sans-serif, system-ui, sans-serif'
    ctx.textBaseline = 'top'
    ctx.fillText(title, pad, pad)
    ctx.drawImage(img, pad, pad + titleH, width, height)
    const blob = await new Promise<Blob | null>((r) => canvas.toBlob(r, 'image/png'))
    if (!blob) return false
    download(blob, fileName(title, 'png'))
    return true
  } finally {
    URL.revokeObjectURL(url)
  }
}
