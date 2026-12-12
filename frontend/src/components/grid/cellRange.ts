import type { Column, GridApi, IRowNode } from 'ag-grid-community'
import type { HydratedItem } from '@/api/types'

/**
 * A block of selected cells, Excel style. The grid's Community edition has no
 * range selection, so the table keeps its own: `anchor` is where the
 * selection started, `end` where it was dragged or extended to. Rows are
 * display indexes (after sort and filter); columns are ids, placed by their
 * current display order.
 */
export interface CellPos {
  rowIndex: number
  colId: string
}

export interface CellRange {
  anchor: CellPos
  end: CellPos
}

export interface RangeBounds {
  top: number
  bottom: number
  /** Positions in `columns` */
  left: number
  right: number
  columns: Column[]
}

/** Columns a selection can cover: every displayed one except the lock and inspect buttons. */
export function selectableColumns(api: GridApi): Column[] {
  return api.getAllDisplayedColumns().filter((c) => !c.getColId().startsWith('_'))
}

export function rangeBounds(api: GridApi, range: CellRange | null): RangeBounds | null {
  if (!range) return null
  const columns = selectableColumns(api)
  const a = columns.findIndex((c) => c.getColId() === range.anchor.colId)
  const b = columns.findIndex((c) => c.getColId() === range.end.colId)
  if (a < 0 || b < 0) return null
  const rows = api.getDisplayedRowCount()
  if (rows === 0) return null
  const clampRow = (r: number) => Math.min(Math.max(r, 0), rows - 1)
  return {
    top: clampRow(Math.min(range.anchor.rowIndex, range.end.rowIndex)),
    bottom: clampRow(Math.max(range.anchor.rowIndex, range.end.rowIndex)),
    left: Math.min(a, b),
    right: Math.max(a, b),
    columns,
  }
}

export function isMultiCell(range: CellRange | null): boolean {
  return (
    !!range &&
    (range.anchor.rowIndex !== range.end.rowIndex || range.anchor.colId !== range.end.colId)
  )
}

/** Every row node a bounds covers, top to bottom. */
export function rowsIn(api: GridApi, b: { top: number; bottom: number }): IRowNode<HydratedItem>[] {
  const out: IRowNode<HydratedItem>[] = []
  for (let r = b.top; r <= b.bottom; r++) {
    const node = api.getDisplayedRowAtIndex(r) as IRowNode<HydratedItem> | undefined
    // Group header rows hold subtotals, not records
    if (node?.data && !('__group' in node.data)) out.push(node)
  }
  return out
}

/** The grid cell under a DOM element (a cell or anything inside one). */
export function cellFromElement(el: EventTarget | null): CellPos | null {
  if (!(el instanceof Element)) return null
  const cell = el.closest('.ag-cell')
  const colId = cell?.getAttribute('col-id')
  const row = cell?.closest('[row-index]')
  const index = row?.getAttribute('row-index')
  if (!cell || !colId || index == null || !/^\d+$/.test(index)) return null
  return { rowIndex: Number(index), colId }
}

export function isBlank(value: unknown): boolean {
  return value == null || value === '' || (Array.isArray(value) && value.length === 0)
}

export type Direction = 'up' | 'down' | 'left' | 'right'

export const ARROW_DIRECTIONS: Record<string, Direction> = {
  ArrowUp: 'up',
  ArrowDown: 'down',
  ArrowLeft: 'left',
  ArrowRight: 'right',
}

/** The neighbouring cell in a direction, or null at the grid's edge. */
export function stepCell(api: GridApi, pos: CellPos, dir: Direction): CellPos | null {
  const columns = selectableColumns(api)
  const c = columns.findIndex((col) => col.getColId() === pos.colId)
  if (c < 0) return null
  const rows = api.getDisplayedRowCount()
  const dr = dir === 'up' ? -1 : dir === 'down' ? 1 : 0
  const dc = dir === 'left' ? -1 : dir === 'right' ? 1 : 0
  const r = pos.rowIndex + dr
  const nc = c + dc
  if (r < 0 || r >= rows || nc < 0 || nc >= columns.length) return null
  return { rowIndex: r, colId: columns[nc].getColId() }
}

/**
 * Where Ctrl+arrow lands, as in Excel: from a filled cell with a filled
 * neighbour, the last filled cell before a gap; otherwise the next filled
 * cell; otherwise the grid's edge.
 */
export function jumpCell(api: GridApi, pos: CellPos, dir: Direction): CellPos {
  const filled = (p: CellPos) => !isBlank(cellValue(api, p))
  let next = stepCell(api, pos, dir)
  if (!next) return pos
  if (filled(pos) && filled(next)) {
    let cur = next
    for (;;) {
      const n = stepCell(api, cur, dir)
      if (!n || !filled(n)) return cur
      cur = n
    }
  }
  for (;;) {
    if (filled(next)) return next
    const n = stepCell(api, next, dir)
    if (!n) return next
    next = n
  }
}

export function cellValue(api: GridApi, pos: CellPos, formatted = false): unknown {
  const rowNode = api.getDisplayedRowAtIndex(pos.rowIndex)
  if (!rowNode) return null
  return api.getCellValue({ rowNode, colKey: pos.colId, useFormatter: formatted })
}

export interface RangeStats {
  cells: number
  count: number
  numeric: number
  sum: number
  min: number
  max: number
  /** Shared unit when every numeric cell is in one unit column family */
  unit: string | null
}

/** Count, sum, average, min and max of a selection, like Excel's status bar. */
export function rangeStats(
  api: GridApi,
  b: RangeBounds,
  unitOf: (colId: string) => string | null
): RangeStats {
  const stats: RangeStats = {
    cells: 0,
    count: 0,
    numeric: 0,
    sum: 0,
    min: Infinity,
    max: -Infinity,
    unit: null,
  }
  const units = new Set<string | null>()
  const cols = b.columns.slice(b.left, b.right + 1)
  for (const node of rowsIn(api, b)) {
    for (const col of cols) {
      stats.cells++
      const v = api.getCellValue({ rowNode: node, colKey: col })
      if (isBlank(v)) continue
      stats.count++
      if (typeof v === 'number' && Number.isFinite(v)) {
        stats.numeric++
        stats.sum += v
        stats.min = Math.min(stats.min, v)
        stats.max = Math.max(stats.max, v)
        units.add(unitOf(col.getColId()))
      }
    }
  }
  if (units.size === 1) stats.unit = [...units][0]
  return stats
}

/** The selection as tab-separated text, the format Excel pastes. */
export function rangeToTsv(api: GridApi, b: RangeBounds): string {
  const cols = b.columns.slice(b.left, b.right + 1)
  return rowsIn(api, b)
    .map((node) =>
      cols
        .map((col) => {
          const raw = api.getCellValue({ rowNode: node, colKey: col })
          const text =
            typeof raw === 'boolean'
              ? raw
                ? 'TRUE'
                : 'FALSE'
              : typeof raw === 'number'
                ? String(raw)
                : String(api.getCellValue({ rowNode: node, colKey: col, useFormatter: true }) ?? '')
          return /[\t\n"]/.test(text) ? `"${text.replace(/"/g, '""')}"` : text
        })
        .join('\t')
    )
    .join('\n')
}
