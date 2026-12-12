import type { GridApi, IRowNode, PostSortRowsParams } from 'ag-grid-community'
import type { FieldDefinition, HydratedItem } from '@/api/types'
import { linkList, linkText } from '@/lib/links'
import { lifecycleLabel } from '@/lib/lifecycle'

/**
 * Group by with subtotals, like a lightweight pivot. AG Grid's row grouping is
 * Enterprise-only, so the table inserts its own header row per group into the
 * row data and keeps each group's records under it:
 * - `postSortRows` puts every record back under its header after a sort;
 * - `alwaysPassFilter` keeps headers visible whatever the column filters say;
 * - collapsing a group hides its records with the external filter.
 */

export const LIFECYCLE_GROUP = 'lifecycle_state'
const LIFECYCLE_ORDER = ['Draft', 'InReview', 'Released', 'Obsolete']
/** Column types a table can be grouped by. */
const GROUPABLE = ['text', 'enum', 'boolean', 'date', 'record_link', 'lookup']
/** Column types that get a subtotal (sum) on group rows. */
export const SUBTOTAL_TYPES = ['number', 'unit_number', 'formula', 'lookup']

export interface GroupInfo {
  key: string
  label: string
  count: number
}

/** A group header row as it sits in the grid's row data. */
export interface GroupRow {
  id: string
  __group: GroupInfo
}

export type GridRow = (HydratedItem & Record<string, unknown> & { __groupKey?: string }) | GroupRow

export function isGroupRow(data: unknown): data is GroupRow {
  return !!data && typeof data === 'object' && '__group' in data
}

export function groupableFields(fields: FieldDefinition[]): FieldDefinition[] {
  return fields.filter((f) => GROUPABLE.includes(f.data_type))
}

const BLANK = '\u0000blank'

/** The group a record falls in: its key and the label shown on the header. */
function groupOf(
  item: HydratedItem,
  by: string,
  field?: FieldDefinition
): { key: string; label: string } {
  if (by === LIFECYCLE_GROUP) {
    const s = item.lifecycle_state ?? 'Draft'
    return { key: s, label: lifecycleLabel(s) }
  }
  let v: unknown
  if (field?.data_type === 'record_link') {
    v = linkList(item.links?.[by]).map(linkText).join(', ')
  } else if (field?.data_type === 'lookup' || field?.data_type === 'formula') {
    const l = item.lookups?.[by]
    v = l && typeof l === 'object' && 'value' in (l as object) ? (l as { value: unknown }).value : l
  } else {
    v = item.properties?.[by]
  }
  if (v == null || v === '') return { key: BLANK, label: '(blank)' }
  if (typeof v === 'boolean') return { key: String(v), label: v ? 'Yes' : 'No' }
  return { key: String(v), label: String(v) }
}

/**
 * Row data with a header row in front of each group, groups in a natural
 * order: choice and lifecycle order, else A to Z, blank last.
 */
export function groupRows(
  rows: (HydratedItem & Record<string, unknown>)[],
  by: string,
  fields: FieldDefinition[]
): { rows: GridRow[]; order: string[] } {
  const field = fields.find((f) => f.key === by)
  const groups = new Map<string, { label: string; rows: GridRow[] }>()
  for (const row of rows) {
    const { key, label } = groupOf(row, by, field)
    const g = groups.get(key) ?? { label, rows: [] }
    g.rows.push({ ...row, __groupKey: key })
    groups.set(key, g)
  }
  const rank = (key: string) => {
    if (key === BLANK) return Number.MAX_SAFE_INTEGER
    if (by === LIFECYCLE_GROUP) return LIFECYCLE_ORDER.indexOf(key)
    if (field?.data_type === 'enum') {
      const i = field.config.options?.indexOf(key) ?? -1
      return i < 0 ? 1e6 : i
    }
    return 0
  }
  const order = [...groups.keys()].sort(
    (a, b) => rank(a) - rank(b) || a.localeCompare(b, undefined, { numeric: true })
  )
  const out: GridRow[] = []
  for (const key of order) {
    const g = groups.get(key)!
    out.push({ id: `group:${key}`, __group: { key, label: g.label, count: g.rows.length } })
    out.push(...g.rows)
  }
  return { rows: out, order }
}

/** After any sort, put each group's records back under its header, groups in `order`. */
export function regroupAfterSort(params: PostSortRowsParams, order: string[]): void {
  const headers = new Map<string, IRowNode>()
  const members = new Map<string, IRowNode[]>()
  for (const node of params.nodes) {
    const data = node.data as GridRow | undefined
    if (isGroupRow(data)) headers.set(data.__group.key, node)
    else {
      const key = (data as { __groupKey?: string } | undefined)?.__groupKey ?? ''
      members.set(key, [...(members.get(key) ?? []), node])
    }
  }
  if (headers.size === 0) return
  const sorted: IRowNode[] = []
  for (const key of order) {
    const h = headers.get(key)
    if (h) sorted.push(h)
    sorted.push(...(members.get(key) ?? []))
  }
  params.nodes.splice(0, params.nodes.length, ...sorted)
}

export interface Subtotal {
  sum: number
  count: number
}

/**
 * Sums of the number columns per group, over the records that pass the
 * column filters (collapsed groups included, so a folded group still shows
 * its totals).
 */
export function computeSubtotals(
  api: GridApi,
  columns: string[],
  passesFilters: (node: IRowNode) => boolean
): { totals: Map<string, Map<string, Subtotal>>; counts: Map<string, number> } {
  const totals = new Map<string, Map<string, Subtotal>>()
  const counts = new Map<string, number>()
  api.forEachNode((node) => {
    const data = node.data as GridRow | undefined
    if (!data || isGroupRow(data) || !passesFilters(node)) return
    const key = data.__groupKey ?? ''
    counts.set(key, (counts.get(key) ?? 0) + 1)
    const byCol = totals.get(key) ?? new Map<string, Subtotal>()
    for (const col of columns) {
      const v = api.getCellValue({ rowNode: node, colKey: col })
      if (typeof v !== 'number' || !Number.isFinite(v)) continue
      const t = byCol.get(col) ?? { sum: 0, count: 0 }
      t.sum += v
      t.count++
      byCol.set(col, t)
    }
    totals.set(key, byCol)
  })
  return { totals, counts }
}
