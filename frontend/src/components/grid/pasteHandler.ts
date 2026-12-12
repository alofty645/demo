import type { GridApi, IRowNode } from 'ag-grid-community'
import type { BulkUpdateRow, FieldDefinition, HydratedItem } from '@/api/types'
import { isLocked } from '@/lib/lifecycle'

/** Field types a pasted, filled or cleared cell can set; links and lookups are skipped. */
export const FILLABLE = new Set(['text', 'number', 'unit_number', 'boolean', 'enum', 'date'])
const PASTEABLE = FILLABLE

/**
 * Parse text copied from Excel or Sheets: tab-separated, one line per row,
 * cells with tabs, newlines or quotes wrapped in double quotes.
 */
export function parseClipboardTable(text: string): string[][] {
  const rows: string[][] = []
  let row: string[] = []
  let cell = ''
  let quoted = false
  let i = 0
  const src = text.replace(/\r\n?/g, '\n')
  while (i < src.length) {
    const c = src[i]
    if (quoted) {
      if (c === '"' && src[i + 1] === '"') {
        cell += '"'
        i += 2
        continue
      }
      if (c === '"') {
        quoted = false
      } else {
        cell += c
      }
    } else if (c === '"' && cell === '') {
      quoted = true
    } else if (c === '\t') {
      row.push(cell)
      cell = ''
    } else if (c === '\n') {
      row.push(cell)
      rows.push(row)
      row = []
      cell = ''
    } else {
      cell += c
    }
    i++
  }
  if (cell !== '' || row.length > 0) {
    row.push(cell)
    rows.push(row)
  }
  return rows
}

/** A pasted cell as the value the field expects; unparseable text is sent as-is for the server to explain. */
export function pastedValue(raw: string, field: FieldDefinition): unknown {
  const text = raw.trim()
  if (text === '') return null
  switch (field.data_type) {
    case 'number':
    case 'unit_number': {
      // Strip commas only as thousands separators ("1,234.5"); a decimal comma
      // ("2,5") goes to the server as text and is refused, never read as 25
      const plain = /^-?\d{1,3}(,\d{3})+(\.\d+)?$/.test(text) ? text.replace(/,/g, '') : text
      const n = plain === '' ? NaN : Number(plain)
      return Number.isFinite(n) ? n : text
    }
    case 'boolean': {
      const t = text.toLowerCase()
      if (['true', 'yes', 'y', '1', 'x'].includes(t)) return true
      if (['false', 'no', 'n', '0'].includes(t)) return false
      return text
    }
    case 'enum':
      return field.config.options?.find((o) => o.toLowerCase() === text.toLowerCase()) ?? text
    default:
      return text
  }
}

export interface PastePlan {
  updates: BulkUpdateRow[]
  /** Row ids in the same order as `updates` */
  rowIds: string[]
  skippedLocked: number
  /** Pasted columns past the grid's last column, or landing on link/ID columns */
  skippedColumns: number
  /** Pasted rows past the grid's last row (never created) */
  skippedRows: number
}

/**
 * Lay a pasted block onto the grid from the focused cell: one block cell per
 * displayed cell, rightwards and downwards in display order.
 */
export function planPaste(
  api: GridApi,
  block: string[][],
  fields: FieldDefinition[],
  start: { rowIndex: number; colId: string },
  updatedAt: (row: HydratedItem) => string
): PastePlan {
  const columns = api.getAllDisplayedColumns()
  const startCol = columns.findIndex((c) => c.getColId() === start.colId)
  const width = Math.max(...block.map((r) => r.length))
  const targets = columns.slice(startCol, startCol + width)
  const targetFields = targets.map((c) => {
    const f = fields.find((field) => field.key === c.getColDef().field)
    return f && PASTEABLE.has(f.data_type) ? f : null
  })
  const skippedColumns = width - targets.length + targetFields.filter((f) => f === null).length

  const plan: PastePlan = {
    updates: [],
    rowIds: [],
    skippedLocked: 0,
    skippedColumns,
    skippedRows: 0,
  }
  const rowCount = api.getDisplayedRowCount()
  block.forEach((cells, r) => {
    const index = start.rowIndex + r
    if (index >= rowCount) {
      plan.skippedRows++
      return
    }
    const node = api.getDisplayedRowAtIndex(index) as IRowNode<HydratedItem> | undefined
    const row = node?.data
    // Group header rows are skipped; the block carries on into the records below
    if (!row || '__group' in row) return
    if (isLocked(row.lifecycle_state)) {
      plan.skippedLocked++
      return
    }
    const properties: Record<string, unknown> = {}
    targetFields.forEach((field, c) => {
      if (field && c < cells.length) properties[field.key] = pastedValue(cells[c], field)
    })
    if (Object.keys(properties).length === 0) return
    plan.updates.push({ id: row.id, expected_updated_at: updatedAt(row), properties })
    plan.rowIds.push(row.id)
  })
  return plan
}
