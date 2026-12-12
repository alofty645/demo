import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import type {
  CellClassParams,
  CellFocusedEvent,
  GridApi,
  SuppressKeyboardEventParams,
} from 'ag-grid-community'
import {
  ARROW_DIRECTIONS,
  type CellPos,
  type CellRange,
  type RangeBounds,
  cellFromElement,
  isMultiCell,
  jumpCell,
  rangeBounds,
  rangeToTsv,
  selectableColumns,
  stepCell,
} from './cellRange'

/** How close to a cell's bottom-right corner (px) a press grabs the fill handle. */
const HANDLE_GRAB = 10

export interface RangeActions {
  /** Drag of the fill handle released over row `toRow` (below the range) */
  onFill: (bounds: RangeBounds, toRow: number) => void
  /** Ctrl+D: copy the range's top row down it (or the row above into a single row) */
  onFillDown: (bounds: RangeBounds) => void
  /** Delete or Backspace on a selection */
  onClear: (bounds: RangeBounds) => void
  onUndo: () => void
  onRedo: () => void
}

const isMod = (e: { ctrlKey: boolean; metaKey: boolean }) => e.ctrlKey || e.metaKey

/**
 * Keys the grid must leave to the table: undo/redo, fill down, select all,
 * clear, and Shift/Ctrl+arrows. Typing, Enter, Tab and F2 stay with the grid.
 */
export function suppressExcelKeys(params: SuppressKeyboardEventParams): boolean {
  if (params.editing) return false
  const e = params.event
  if (e.type !== 'keydown') return false
  if (e.key === 'Delete' || e.key === 'Backspace') return true
  if (ARROW_DIRECTIONS[e.key] && (e.shiftKey || isMod(e))) return true
  return isMod(e) && ['z', 'y', 'd', 'a'].includes(e.key.toLowerCase())
}

/**
 * Excel-style cell selection on AG Grid Community: click and drag or
 * Shift+click/arrows to select a block, Ctrl+arrows to jump to the edge of the
 * data, Ctrl+A for everything, Ctrl+C to copy it as Excel-ready text, and a
 * fill handle on the block's bottom-right corner.
 */
export function useCellRange(api: GridApi | null, actions: RangeActions) {
  const [range, setRangeState] = useState<CellRange | null>(null)
  const [fillTo, setFillToState] = useState<number | null>(null)
  const rangeRef = useRef<CellRange | null>(null)
  const fillToRef = useRef<number | null>(null)
  const dragging = useRef<'select' | 'fill' | null>(null)
  // Set while our own mouse handling moves focus, so the focus event doesn't collapse the range
  const keepRangeOnFocus = useRef(false)
  const actionsRef = useRef(actions)
  actionsRef.current = actions

  const refresh = useCallback(() => api?.refreshCells(), [api])

  const setRange = useCallback(
    (next: CellRange | null) => {
      rangeRef.current = next
      setRangeState(next)
      refresh()
    },
    [refresh]
  )

  const setFillTo = useCallback(
    (row: number | null) => {
      if (fillToRef.current === row) return
      fillToRef.current = row
      setFillToState(row)
      refresh()
    },
    [refresh]
  )

  const bounds = useCallback(() => (api ? rangeBounds(api, rangeRef.current) : null), [api])

  // Class rules read the refs, so column definitions never need rebuilding
  const cellClassRules = useMemo(() => {
    const where = (p: CellClassParams) => {
      const b = api ? rangeBounds(api, rangeRef.current) : null
      const row = p.node.rowIndex
      if (!b || row == null) return null
      const col = b.columns.findIndex((c) => c.getColId() === p.column.getColId())
      return { b, row, col, inCols: col >= b.left && col <= b.right }
    }
    const inRange = (p: CellClassParams) => {
      const w = where(p)
      return !!w && w.inCols && w.row >= w.b.top && w.row <= w.b.bottom
    }
    const multi = () => isMultiCell(rangeRef.current) || fillToRef.current != null
    return {
      'cell-range': (p: CellClassParams) => multi() && inRange(p),
      'cell-range-top': (p: CellClassParams) =>
        multi() && inRange(p) && where(p)!.row === where(p)!.b.top,
      'cell-range-bottom': (p: CellClassParams) =>
        multi() && inRange(p) && where(p)!.row === where(p)!.b.bottom,
      'cell-range-left': (p: CellClassParams) =>
        multi() && inRange(p) && where(p)!.col === where(p)!.b.left,
      'cell-range-right': (p: CellClassParams) =>
        multi() && inRange(p) && where(p)!.col === where(p)!.b.right,
      'cell-fill-handle': (p: CellClassParams) => {
        const w = where(p)
        return !!w && fillToRef.current == null && w.row === w.b.bottom && w.col === w.b.right
      },
      'cell-fill-preview': (p: CellClassParams) => {
        const w = where(p)
        const to = fillToRef.current
        return !!w && to != null && w.inCols && w.row > w.b.bottom && w.row <= to
      },
    }
  }, [api])

  // Sorting or filtering moves rows under the selection: start again
  useEffect(() => {
    if (!api) return
    const reset = () => setRange(null)
    api.addEventListener('sortChanged', reset)
    api.addEventListener('filterChanged', reset)
    api.addEventListener('rowDataUpdated', refresh)
    return () => {
      if (api.isDestroyed()) return
      api.removeEventListener('sortChanged', reset)
      api.removeEventListener('filterChanged', reset)
      api.removeEventListener('rowDataUpdated', refresh)
    }
  }, [api, setRange, refresh])

  /** Keyboard moves (Tab, Enter, arrows) select the cell they land on. */
  const onCellFocused = useCallback(
    (e: CellFocusedEvent) => {
      if (keepRangeOnFocus.current) return
      const colId = typeof e.column === 'string' ? e.column : e.column?.getColId()
      if (e.rowIndex == null || !colId || colId.startsWith('_') || e.rowPinned) return
      const cell = { rowIndex: e.rowIndex, colId }
      setRange({ anchor: cell, end: cell })
    },
    [setRange]
  )

  const showCell = useCallback(
    (pos: CellPos) => {
      api?.ensureIndexVisible(pos.rowIndex)
      api?.ensureColumnVisible(pos.colId)
    },
    [api]
  )

  const onMouseDownCapture = useCallback(
    (e: React.MouseEvent) => {
      if (!api || e.button !== 0) return
      const cell = cellFromElement(e.target)
      if (!cell || cell.colId.startsWith('_')) return
      if (api.getEditingCells().length > 0) return
      const b = bounds()
      // The fill handle: the bottom-right corner of the selection's last cell
      if (b && cell.rowIndex === b.bottom && cell.colId === b.columns[b.right].getColId()) {
        const rect = (e.target as Element).closest('.ag-cell')!.getBoundingClientRect()
        if (rect.right - e.clientX <= HANDLE_GRAB && rect.bottom - e.clientY <= HANDLE_GRAB) {
          e.preventDefault()
          e.stopPropagation()
          dragging.current = 'fill'
          setFillTo(b.bottom)
          return
        }
      }
      keepRangeOnFocus.current = true
      if (e.shiftKey && rangeRef.current) {
        setRange({ anchor: rangeRef.current.anchor, end: cell })
      } else {
        setRange({ anchor: cell, end: cell })
        dragging.current = 'select'
      }
    },
    [api, bounds, setRange, setFillTo]
  )

  const onMouseOver = useCallback(
    (e: React.MouseEvent) => {
      if (!dragging.current || !rangeRef.current) return
      const cell = cellFromElement(e.target)
      if (!cell || cell.colId.startsWith('_')) return
      if (dragging.current === 'select') {
        const end = rangeRef.current.end
        if (end.rowIndex !== cell.rowIndex || end.colId !== cell.colId) {
          setRange({ anchor: rangeRef.current.anchor, end: cell })
        }
      } else {
        const b = bounds()
        if (b) setFillTo(Math.max(cell.rowIndex, b.bottom))
      }
    },
    [bounds, setRange, setFillTo]
  )

  useEffect(() => {
    const up = () => {
      if (dragging.current === 'fill') {
        const b = bounds()
        const to = fillToRef.current
        setFillTo(null)
        if (b && to != null && to > b.bottom) actionsRef.current.onFill(b, to)
      }
      dragging.current = null
      setTimeout(() => (keepRangeOnFocus.current = false))
    }
    document.addEventListener('mouseup', up)
    return () => document.removeEventListener('mouseup', up)
  }, [bounds, setFillTo])

  const onKeyDown = useCallback(
    (e: React.KeyboardEvent) => {
      if (!api || api.getEditingCells().length > 0) return
      const target = e.target as HTMLElement
      // Typing in a filter box or a popup editor is not a grid command
      if (target.closest('input, textarea, [contenteditable="true"]')) return
      if (!target.closest('.ag-cell, .ag-body, .ag-center-cols-viewport, .ag-root')) return
      const key = e.key.toLowerCase()
      const mod = isMod(e)

      if (mod && (key === 'y' || (key === 'z' && e.shiftKey))) {
        e.preventDefault()
        actionsRef.current.onRedo()
        return
      }
      if (mod && key === 'z') {
        e.preventDefault()
        actionsRef.current.onUndo()
        return
      }

      const r = rangeRef.current
      if (!r) return
      const b = bounds()

      if (mod && key === 'a') {
        e.preventDefault()
        const cols = selectableColumns(api)
        const last = api.getDisplayedRowCount() - 1
        if (cols.length === 0 || last < 0) return
        setRange({
          anchor: { rowIndex: 0, colId: cols[0].getColId() },
          end: { rowIndex: last, colId: cols[cols.length - 1].getColId() },
        })
        return
      }
      if (mod && key === 'd') {
        e.preventDefault()
        if (b) actionsRef.current.onFillDown(b)
        return
      }
      if (e.key === 'Delete' || e.key === 'Backspace') {
        e.preventDefault()
        if (b) actionsRef.current.onClear(b)
        return
      }
      if (e.key === 'Escape' && isMultiCell(r)) {
        setRange({ anchor: r.anchor, end: r.anchor })
        return
      }

      const dir = ARROW_DIRECTIONS[e.key]
      if (!dir || (!e.shiftKey && !mod)) return
      e.preventDefault()
      if (e.shiftKey) {
        // Grow or shrink the selection; the active cell stays put
        const end = mod ? jumpCell(api, r.end, dir) : (stepCell(api, r.end, dir) ?? r.end)
        setRange({ anchor: r.anchor, end })
        showCell(end)
      } else {
        const to = jumpCell(api, r.anchor, dir)
        // Scroll first so the cell exists to take the browser's focus
        setRange({ anchor: to, end: to })
        showCell(to)
        setTimeout(() => api.setFocusedCell(to.rowIndex, to.colId), 30)
      }
    },
    [api, bounds, setRange, showCell]
  )

  /** Ctrl+C copies the selection as tab-separated text, ready for Excel. */
  const onCopy = useCallback(
    (e: React.ClipboardEvent) => {
      if (!api || api.getEditingCells().length > 0) return
      const target = e.target as HTMLElement
      if (target.closest('input, textarea, [contenteditable="true"]')) return
      const b = bounds()
      if (!b) return
      e.preventDefault()
      e.clipboardData.setData('text/plain', rangeToTsv(api, b))
      api.flashCells({
        rowNodes: Array.from({ length: b.bottom - b.top + 1 }, (_, i) =>
          api.getDisplayedRowAtIndex(b.top + i)
        ).filter((n) => !!n),
        columns: b.columns.slice(b.left, b.right + 1),
      })
    },
    [api, bounds]
  )

  return {
    range,
    fillTo,
    bounds,
    setRange,
    cellClassRules,
    onCellFocused,
    handlers: { onMouseDownCapture, onMouseOver, onKeyDown, onCopy },
  }
}
