import type { FieldDefinition, ItemTypeWithFields, ProgressSeries } from '@/api/types'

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

/** Each progress line keeps its colour whichever lines are shown. */
export const PROGRESS_COLORS: Record<ProgressSeries, string> = {
  created: SERIES_COLORS[0],
  submitted: SERIES_COLORS[1],
  released: SERIES_COLORS[2],
}

export const LIFECYCLE_KEY = 'lifecycle_state'
const GROUPABLE = ['text', 'enum', 'boolean', 'record_link']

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
