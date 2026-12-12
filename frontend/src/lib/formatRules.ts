import type { GridApi, IRowNode } from 'ag-grid-community'
import type { FieldDefinition, FormatColor, FormatOperator, FormatRule } from '@/api/types'

/** Colours a rule can paint: a tint behind the text, and the solid colour for swatches and Excel. */
export const FORMAT_COLORS: { key: FormatColor; label: string; swatch: string; excel: string }[] = [
  { key: 'red', label: 'Red', swatch: 'oklch(0.63 0.21 25)', excel: 'FFF4C7C3' },
  { key: 'amber', label: 'Amber', swatch: 'oklch(0.77 0.17 70)', excel: 'FFFCE8B2' },
  { key: 'green', label: 'Green', swatch: 'oklch(0.65 0.17 150)', excel: 'FFB7E1CD' },
  { key: 'blue', label: 'Blue', swatch: 'oklch(0.62 0.19 255)', excel: 'FFC6DAFC' },
  { key: 'purple', label: 'Purple', swatch: 'oklch(0.6 0.2 300)', excel: 'FFE1CFF5' },
  { key: 'grey', label: 'Grey', swatch: 'oklch(0.55 0 0)', excel: 'FFE0E0E0' },
]

export const OPERATOR_LABELS: Record<FormatOperator, string> = {
  lt: 'is less than',
  lte: 'is at most',
  gt: 'is more than',
  gte: 'is at least',
  eq: 'is',
  ne: 'is not',
  contains: 'contains',
  blank: 'is blank',
  not_blank: 'is not blank',
}

const NUMERIC = ['number', 'unit_number', 'formula', 'lookup']

/** Conditions that make sense for a column type. */
export function operatorsFor(field: FieldDefinition | undefined): FormatOperator[] {
  if (!field) return []
  if (NUMERIC.includes(field.data_type) || field.data_type === 'date') {
    return ['lt', 'lte', 'gt', 'gte', 'eq', 'ne', 'blank', 'not_blank']
  }
  if (field.data_type === 'text') return ['eq', 'ne', 'contains', 'blank', 'not_blank']
  return ['eq', 'ne', 'blank', 'not_blank']
}

/** Columns a rule can be about. */
export function formattableFields(fields: FieldDefinition[]): FieldDefinition[] {
  return fields.filter((f) => !['record_link', 'windchill'].includes(f.data_type))
}

/** Columns a rule on `field` can compare against (same kind: numbers with numbers, dates with dates). */
export function comparableFields(
  field: FieldDefinition | undefined,
  fields: FieldDefinition[]
): FieldDefinition[] {
  if (!field) return []
  const numeric = NUMERIC.includes(field.data_type)
  const date = field.data_type === 'date'
  if (!numeric && !date) return []
  return fields.filter(
    (f) =>
      f.key !== field.key &&
      ((numeric && NUMERIC.includes(f.data_type)) || (date && f.data_type === 'date'))
  )
}

const blank = (v: unknown) => v == null || v === '' || (Array.isArray(v) && v.length === 0)

function compare(a: unknown, b: unknown): number | null {
  if (blank(a) || blank(b)) return null
  if (typeof a === 'number' && typeof b === 'number') return a - b
  const na = typeof a === 'number' ? a : Number(a)
  const nb = typeof b === 'number' ? b : Number(b)
  if (typeof a === 'number' || typeof b === 'number') {
    return Number.isFinite(na) && Number.isFinite(nb) ? na - nb : null
  }
  // Dates (ISO text) and text compare as strings, ignoring case
  const sa = String(a).toLowerCase()
  const sb = String(b).toLowerCase()
  return sa < sb ? -1 : sa > sb ? 1 : 0
}

/** Does a rule hold for one record? `valueOf` reads a column's value on it. */
export function ruleMatches(rule: FormatRule, valueOf: (key: string) => unknown): boolean {
  const v = valueOf(rule.field_key)
  switch (rule.operator) {
    case 'blank':
      return blank(v)
    case 'not_blank':
      return !blank(v)
    case 'contains':
      return (
        !blank(v) &&
        String(v)
          .toLowerCase()
          .includes(String(rule.value ?? '').toLowerCase())
      )
  }
  const other = rule.compare_to ? valueOf(rule.compare_to) : rule.value
  if (typeof v === 'boolean' || typeof other === 'boolean') {
    const eq = Boolean(v) === Boolean(other)
    return rule.operator === 'eq' ? eq : rule.operator === 'ne' ? !eq : false
  }
  const c = compare(v, other)
  if (c === null) return rule.operator === 'ne' && !blank(v) !== !blank(other)
  switch (rule.operator) {
    case 'lt':
      return c < 0
    case 'lte':
      return c <= 0
    case 'gt':
      return c > 0
    case 'gte':
      return c >= 0
    case 'eq':
      return c === 0
    case 'ne':
      return c !== 0
  }
  return false
}

export interface RowColours {
  row: FormatColor | null
  cells: Map<string, FormatColor>
}

/**
 * Colours for one row: the first matching row rule paints the row, the first
 * matching cell rule per column paints that cell (earlier rules win).
 */
export function rowColours(api: GridApi, node: IRowNode, rules: FormatRule[]): RowColours {
  const out: RowColours = { row: null, cells: new Map() }
  if (!node.data || node.data.__group || rules.length === 0) return out
  const cache = new Map<string, unknown>()
  const valueOf = (key: string) => {
    if (!cache.has(key)) {
      let v: unknown = null
      try {
        v = api.getCellValue({ rowNode: node, colKey: key })
      } catch {
        v = null
      }
      cache.set(key, v)
    }
    return cache.get(key)
  }
  for (const rule of rules) {
    if (rule.apply_to === 'row' ? out.row : out.cells.has(rule.field_key)) continue
    if (!ruleMatches(rule, valueOf)) continue
    if (rule.apply_to === 'row') out.row = rule.color
    else out.cells.set(rule.field_key, rule.color)
  }
  return out
}

/** A one-line description, e.g. "Weight kg is more than 20". */
export function describeRule(rule: FormatRule, fields: FieldDefinition[]): string {
  const name = (k: string) => fields.find((f) => f.key === k)?.name ?? k
  const op = OPERATOR_LABELS[rule.operator]
  if (rule.operator === 'blank' || rule.operator === 'not_blank') {
    return `${name(rule.field_key)} ${op}`
  }
  const rhs = rule.compare_to ? name(rule.compare_to) : String(rule.value ?? '')
  return `${name(rule.field_key)} ${op} ${rhs}`
}
