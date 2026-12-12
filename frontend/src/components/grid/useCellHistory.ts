import { useCallback, useEffect, useRef, useState } from 'react'
import type { GridApi, IRowNode } from 'ag-grid-community'
import type { QueryClient } from '@tanstack/react-query'
import { toast } from 'sonner'
import { ApiRequestError, bulkUpdateItems, updateItem } from '@/api/client'
import type { FieldDefinition, HydratedItem, LinkValue, UpdateItem } from '@/api/types'
import { firstDetail, linkList } from '@/lib/links'
import { notifySaveRefused } from '@/lib/editConflict'

/** One cell's value before and after a change, as the API takes them. */
export interface CellChange {
  id: string
  key: string
  kind: 'property' | 'link'
  before: unknown
  after: unknown
}

interface HistoryEntry {
  label: string
  changes: CellChange[]
}

/** A change to make; `before` is read from the loaded rows. */
export interface CellWrite {
  id: string
  key: string
  after: unknown
}

const MAX_HISTORY = 100

interface Options {
  slug: string | undefined
  fields: FieldDefinition[]
  gridApi: GridApi | null
  queryClient: QueryClient
  /** Refresh dashboards and quality counts after a save */
  onSaved: () => void
  /** Rebuild the grid from the server's rows after a refused save */
  reloadItems: () => void
}

/**
 * Every write the grid makes (typing, link picks, paste, fill, clear, undo
 * and redo) goes through here, so they all use the same save path: the normal
 * record endpoints, with lifecycle locks, column rules, edit conflicts and the
 * audit trail applied by the server exactly as for any other edit.
 *
 * Undo only ever reverses the person's own saved changes from this page, and
 * refuses when someone else has changed one of those cells since.
 */
export function useCellHistory({
  slug,
  fields,
  gridApi,
  queryClient,
  onSaved,
  reloadItems,
}: Options) {
  const [undoStack, setUndoStack] = useState<HistoryEntry[]>([])
  const [redoStack, setRedoStack] = useState<HistoryEntry[]>([])
  // Cells a multi-cell save could not write, as `${rowId}:${fieldKey}` → message
  const [cellErrors, setCellErrors] = useState<Map<string, string>>(new Map())
  const busy = useRef(false)

  // History belongs to one table
  useEffect(() => {
    setUndoStack([])
    setRedoStack([])
    setCellErrors(new Map())
  }, [slug])

  const rowsInCache = useCallback(
    () => queryClient.getQueryData<HydratedItem[]>(['items', slug]) ?? [],
    [queryClient, slug]
  )

  // Edits to one row run one at a time, each sending the updated_at the
  // previous save returned, so quick consecutive edits never conflict.
  const rowSaveQueue = useRef(new Map<string, Promise<boolean>>())
  const savedUpdatedAt = useRef(new Map<string, string>())

  const expectedFor = useCallback(
    (id: string) =>
      savedUpdatedAt.current.get(id) ?? rowsInCache().find((row) => row.id === id)?.updated_at,
    [rowsInCache]
  )

  const storeSaved = useCallback(
    (updated: HydratedItem[]) => {
      for (const row of updated) savedUpdatedAt.current.set(row.id, row.updated_at)
      queryClient.setQueryData<HydratedItem[]>(['items', slug], (old) =>
        old?.map((row) => updated.find((u) => u.id === row.id) ?? row)
      )
      queryClient.invalidateQueries({ queryKey: ['items', slug] })
      for (const row of updated) queryClient.invalidateQueries({ queryKey: ['item', row.id] })
      queryClient.invalidateQueries({ queryKey: ['itemGraph'] })
      onSaved()
    },
    [queryClient, slug, onSaved]
  )

  /** Save one row's change after any earlier save of that row. */
  const saveRow = useCallback(
    (id: string, change: Pick<UpdateItem, 'properties' | 'links'>): Promise<boolean> => {
      const run = async () => {
        const expected = expectedFor(id)
        if (!expected) return false
        try {
          const updated = await updateItem(id, { ...change, expected_updated_at: expected })
          storeSaved([updated])
          return true
        } catch (error) {
          savedUpdatedAt.current.delete(id)
          if (!notifySaveRefused(error, reloadItems)) {
            // Rule failures carry the reason per field, e.g. "Already used by BRK-1042"
            const detail = error instanceof ApiRequestError ? firstDetail(error.details) : null
            toast.error(detail ?? (error as Error).message)
          }
          // Put the grid back to the saved values; nothing unsaved stays on screen
          reloadItems()
          return false
        }
      }
      const previous = rowSaveQueue.current.get(id) ?? Promise.resolve(true)
      const next = previous.then(run)
      rowSaveQueue.current.set(id, next)
      next.finally(() => {
        if (rowSaveQueue.current.get(id) === next) {
          rowSaveQueue.current.delete(id)
          savedUpdatedAt.current.delete(id)
        }
      })
      return next
    },
    [expectedFor, storeSaved, reloadItems]
  )

  /** Several rows' property changes in one all-or-nothing request. */
  const saveBulk = useCallback(
    async (
      changes: CellChange[],
      values: 'before' | 'after',
      failTitle?: string
    ): Promise<boolean> => {
      if (!slug) return false
      // Let single-cell saves finish first so every row's updated_at is current
      await Promise.allSettled([...rowSaveQueue.current.values()])
      const byRow = new Map<string, Record<string, unknown>>()
      for (const c of changes) {
        const props = byRow.get(c.id) ?? {}
        props[c.key] = c[values]
        byRow.set(c.id, props)
      }
      const rowIds = [...byRow.keys()]
      const updates = rowIds.map((id) => ({
        id,
        expected_updated_at: expectedFor(id) ?? '',
        properties: byRow.get(id)!,
      }))
      try {
        const updated = await bulkUpdateItems(slug, updates)
        setCellErrors(new Map())
        storeSaved(updated)
        return true
      } catch (error) {
        if (error instanceof ApiRequestError && error.status === 422 && error.details) {
          const failed = new Map<string, string>()
          for (const [key, msg] of Object.entries(error.details)) {
            const [index, field] = key.split('.')
            const rowId = rowIds[Number(index)]
            if (rowId && field) failed.set(`${rowId}:${field}`, String(msg))
          }
          setCellErrors(failed)
          const first = failed.values().next().value
          toast.error(
            failTitle ??
              `Nothing saved: ${failed.size} cell${failed.size === 1 ? '' : 's'} broke the rules`,
            { description: first }
          )
        } else if (!notifySaveRefused(error, reloadItems)) {
          toast.error((error as Error).message)
        }
        reloadItems()
        return false
      }
    },
    [slug, expectedFor, storeSaved, reloadItems]
  )

  /** Write changes using their `before` or `after` values. */
  const apply = useCallback(
    (changes: CellChange[], values: 'before' | 'after', failTitle?: string): Promise<boolean> => {
      const rows = new Set(changes.map((c) => c.id))
      // Link edits are always one cell on one row; they need the record endpoint
      if (rows.size === 1 && changes.some((c) => c.kind === 'link')) {
        const properties: Record<string, unknown> = {}
        const links: Record<string, LinkValue> = {}
        for (const c of changes) {
          if (c.kind === 'link') links[c.key] = c[values] as LinkValue
          else properties[c.key] = c[values]
        }
        return saveRow(changes[0].id, { properties, links })
      }
      if (changes.length === 1) {
        const c = changes[0]
        return saveRow(c.id, { properties: { [c.key]: c[values] } })
      }
      return saveBulk(
        changes.filter((c) => c.kind === 'property'),
        values,
        failTitle
      )
    },
    [saveRow, saveBulk]
  )

  const currentValue = useCallback(
    (row: HydratedItem | undefined, key: string, kind: CellChange['kind']): unknown => {
      if (!row) return null
      if (kind === 'property') return row.properties?.[key] ?? null
      const field = fields.find((f) => f.key === key)
      const ids = linkList(row.links?.[key]).map((l) => l.target_id)
      return field?.config.allow_multiple ? ids : (ids[0] ?? null)
    },
    [fields]
  )

  const push = useCallback((entry: HistoryEntry) => {
    setUndoStack((s) => [...s.slice(-(MAX_HISTORY - 1)), entry])
    setRedoStack([])
  }, [])

  /**
   * Save cells and remember them for undo. Unchanged cells are dropped;
   * resolves to whether the save went through.
   */
  const write = useCallback(
    async (writes: CellWrite[], label: string, kind: CellChange['kind'] = 'property') => {
      const rows = rowsInCache()
      const changes: CellChange[] = writes
        .map((w) => ({
          id: w.id,
          key: w.key,
          kind,
          before: currentValue(
            rows.find((r) => r.id === w.id),
            w.key,
            kind
          ),
          after: w.after,
        }))
        .filter((c) => !sameValue(c.before, c.after))
      if (changes.length === 0) return true
      const ok = await apply(changes, 'after')
      if (ok) push({ label, changes })
      return ok
    },
    [rowsInCache, currentValue, apply, push]
  )

  const flash = useCallback(
    (changes: CellChange[]) => {
      if (!gridApi) return
      // Wait for the saved rows to reach the grid
      setTimeout(() => {
        const nodes = [...new Set(changes.map((c) => c.id))]
          .map((id) => gridApi.getRowNode(id))
          .filter((n): n is IRowNode => !!n)
        if (nodes[0]) gridApi.ensureNodeVisible(nodes[0])
        gridApi.flashCells({ rowNodes: nodes, columns: [...new Set(changes.map((c) => c.key))] })
      }, 50)
    },
    [gridApi]
  )

  const step = useCallback(
    async (direction: 'undo' | 'redo') => {
      const from = direction === 'undo' ? undoStack : redoStack
      const entry = from[from.length - 1]
      if (!entry || busy.current) return
      busy.current = true
      const dropFrom = direction === 'undo' ? setUndoStack : setRedoStack
      const pushTo = direction === 'undo' ? setRedoStack : setUndoStack
      try {
        // Never overwrite someone else's later change
        const expected = direction === 'undo' ? 'after' : 'before'
        const rows = rowsInCache()
        const moved = entry.changes.find(
          (c) =>
            !sameValue(
              currentValue(
                rows.find((r) => r.id === c.id),
                c.key,
                c.kind
              ),
              c[expected]
            )
        )
        if (moved) {
          const row = rows.find((r) => r.id === moved.id)
          const name = fields.find((f) => f.key === moved.key)?.name ?? moved.key
          toast.error(`Can't ${direction}: ${entry.label}`, {
            description: row
              ? `${name} on ${row.item_code} has changed since.`
              : 'One of the records has gone.',
          })
          dropFrom((s) => s.slice(0, -1))
          return
        }
        // e.g. undoing a duplicate fix would bring the duplicate back: the column rules refuse it
        const ok = await apply(
          entry.changes,
          direction === 'undo' ? 'before' : 'after',
          `Can't ${direction}: it would break the column rules`
        )
        dropFrom((s) => s.slice(0, -1))
        if (ok) {
          pushTo((s) => [...s, entry])
          toast.success(`${direction === 'undo' ? 'Undid' : 'Redid'}: ${entry.label}`)
          flash(entry.changes)
        }
      } finally {
        busy.current = false
      }
    },
    [undoStack, redoStack, rowsInCache, currentValue, fields, apply, flash]
  )

  const undo = useCallback(() => step('undo'), [step])
  const redo = useCallback(() => step('redo'), [step])

  return {
    write,
    undo,
    redo,
    undoLabel: undoStack[undoStack.length - 1]?.label ?? null,
    redoLabel: redoStack[redoStack.length - 1]?.label ?? null,
    cellErrors,
    setCellErrors,
  }
}

/** Values compared the way the API stores them: blank is null, units drop out. */
export function sameValue(a: unknown, b: unknown): boolean {
  return JSON.stringify(normalize(a)) === JSON.stringify(normalize(b))
}

function normalize(v: unknown): unknown {
  if (v === undefined || v === '' || (Array.isArray(v) && v.length === 0)) return null
  if (v && typeof v === 'object' && !Array.isArray(v) && 'value' in v) {
    return normalize((v as { value: unknown }).value)
  }
  return v
}
