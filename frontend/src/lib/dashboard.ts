import type {
  ChartFilter,
  ChartMeasure,
  DateStep,
  FieldDefinition,
  ItemTypeWithFields,
  ProgressSeries,
} from '@/api/types'

/**
 * Categorical palette, dark steps (the app is dark only). Validated with the
 * dataviz palette checker against the #0a0a0a surface: lightness band, chroma,
 * adjacent CVD separation (worst ΔE 10.1) and 3:1 contrast all pass.
 * Slots are assigned in this fixed order, never cycled.
 */
export const SERIES_COLORS = [
  '#338ced',
  '#e76624',
  '#00a888',
  '#d28e05',
  '#e24d8b',
  '#0aac23',
  '#9887ef',
  '#eb6263',
]
/** "Other" and "(blank)" buckets recede rather than take a hue. */
export const MUTED_FILL = '#5c5c5c'
export const SURFACE = 'oklch(0.145 0 0)'
export const GRID = 'oklch(0.269 0 0)'
export const TEXT_MUTED = 'oklch(0.708 0 0)'
/** The same tokens in hex, for ECharts (it can't read oklch). */
export const HEX = {
  surface: '#0a0a0a',
  grid: '#262626',
  text: '#fafafa',
  muted: '#a1a1a1',
  popover: '#171717',
}

/** Each progress line keeps its colour whichever lines are shown. */
export const PROGRESS_COLORS: Record<ProgressSeries, string> = {
  created: SERIES_COLORS[0],
  submitted: SERIES_COLORS[1],
  released: SERIES_COLORS[2],
}

export const LIFECYCLE_KEY = 'lifecycle_state'
const GROUPABLE = ['text', 'enum', 'boolean', 'record_link', 'date']
export const NUMERIC = ['number', 'unit_number']

export const SERIES_OPTIONS: { key: ProgressSeries; label: string }[] = [
  { key: 'created', label: 'Created' },
  { key: 'submitted', label: 'Submitted for review' },
  { key: 'released', label: 'Released' },
]

export function groupableFields(itemType: ItemTypeWithFields): FieldDefinition[] {
  return itemType.fields.filter((f) => GROUPABLE.includes(f.data_type))
}

export function groupLabel(itemType: ItemTypeWithFields, key: string) {
  if (key === LIFECYCLE_KEY) return 'Lifecycle state'
  return itemType.fields.find((f) => f.key === key)?.name ?? key
}

export function numericFields(itemType: ItemTypeWithFields): FieldDefinition[] {
  return itemType.fields.filter((f) => NUMERIC.includes(f.data_type))
}

export function dateFields(itemType: ItemTypeWithFields): FieldDefinition[] {
  return itemType.fields.filter((f) => f.data_type === 'date')
}

export function isDateColumn(itemType: ItemTypeWithFields, key: string | undefined) {
  return !!key && itemType.fields.find((f) => f.key === key)?.data_type === 'date'
}

export function isNumberColumn(itemType: ItemTypeWithFields, key: string | undefined) {
  const t = itemType.fields.find((f) => f.key === key)?.data_type
  return !!t && NUMERIC.includes(t)
}

export const STEP_OPTIONS: { value: DateStep; label: string }[] = [
  { value: 'day', label: 'Day' },
  { value: 'week', label: 'Week' },
  { value: 'month', label: 'Month' },
  { value: 'quarter', label: 'Quarter' },
  { value: 'year', label: 'Year' },
]

export const MEASURE_WORDS: Record<ChartMeasure, string> = {
  count: 'Number of records',
  sum: 'Total',
  avg: 'Average',
  min: 'Smallest',
  max: 'Largest',
}

/** "Total weight kg", "Number of records". */
export function measureName(measure: ChartMeasure, valueField: string | null | undefined) {
  return measure === 'count' ? 'Records' : `${MEASURE_WORDS[measure]} ${valueField ?? ''}`.trim()
}

export const OTHER_KEY = '__other__'

/**
 * Outcome words keep their everyday meaning: a "Fail" slice drawn green next to an
 * orange "Pass" reads backwards to anyone glancing at the chart.
 */
const OUTCOME_COLORS: Record<string, string> = {
  pass: SERIES_COLORS[5],
  passed: SERIES_COLORS[5],
  fail: SERIES_COLORS[7],
  failed: SERIES_COLORS[7],
  'not run': MUTED_FILL,
}

/** Colour of series `i`; blank and "Other" recede, pass/fail keep green/red. */
export function seriesColor(i: number, key: string | null) {
  if (key === null || key === OTHER_KEY) return MUTED_FILL
  return OUTCOME_COLORS[key.toLowerCase()] ?? SERIES_COLORS[i % SERIES_COLORS.length]
}

export function formatNumber(n: number) {
  return n.toLocaleString(undefined, { maximumFractionDigits: Math.abs(n) < 10 ? 2 : 1 })
}

export function formatDate(iso: string) {
  const d = new Date(`${iso}T00:00:00`)
  return Number.isNaN(d.getTime())
    ? iso
    : d.toLocaleDateString(undefined, { day: 'numeric', month: 'short', year: 'numeric' })
}

/** A short description of a filter, e.g. "Result: Pass, Fail" or "Run on from 1 Mar 2027". */
export function describeFilter(
  nameOf: (key: string) => string,
  f: ChartFilter,
  labels?: Record<string, string>
): string {
  const name = nameOf(f.column)
  const show = (v: number | string) =>
    typeof v === 'string' && /^\d{4}-\d{2}-\d{2}$/.test(v) ? formatDate(v) : String(v)
  if (f.values) {
    const vals = f.values.map((v) =>
      v === null ? '(blank)' : f.step ? stepLabel(f.step, v) : (labels?.[v] ?? v)
    )
    return `${name}: ${vals.length > 3 ? `${vals.slice(0, 3).join(', ')} +${vals.length - 3}` : vals.join(', ')}`
  }
  if (f.min !== undefined && f.max !== undefined) return `${name}: ${show(f.min)} to ${show(f.max)}`
  if (f.min !== undefined) return `${name} from ${show(f.min)}`
  if (f.max !== undefined) return `${name} up to ${show(f.max)}`
  return name
}

/** The label of a date bucket key (the step's first day), as the server writes it. */
export function stepLabel(step: DateStep, key: string) {
  const d = new Date(`${key}T00:00:00`)
  if (Number.isNaN(d.getTime())) return key
  const month = d.toLocaleDateString(undefined, { month: 'short' })
  switch (step) {
    case 'day':
      return formatDate(key)
    case 'week':
      return `Week of ${formatDate(key)}`
    case 'month':
      return `${month} ${d.getFullYear()}`
    case 'quarter':
      return `Q${Math.floor(d.getMonth() / 3) + 1} ${d.getFullYear()}`
    case 'year':
      return String(d.getFullYear())
  }
}
