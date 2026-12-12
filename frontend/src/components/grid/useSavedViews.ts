import { useCallback, useEffect, useRef, useState } from 'react'
import type { ColumnState, GridApi } from 'ag-grid-community'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { toast } from 'sonner'
import { createView, deleteView, listViews, updateView } from '@/api/client'
import type { GridViewState, SavedView } from '@/api/types'
import { useActorId } from '@/lib/actor'

const LAYOUT_EVENTS = [
  'columnMoved',
  'columnResized',
  'columnVisible',
  'columnPinned',
  'sortChanged',
  'filterChanged',
] as const

function captureState(api: GridApi, groupBy: string | null): GridViewState {
  return {
    version: 1,
    columns: api.getColumnState().map((c) => ({
      colId: c.colId,
      width: c.width,
      flex: c.flex,
      hide: c.hide,
      pinned: c.pinned,
      sort: c.sort,
      sortIndex: c.sortIndex,
    })),
    filter: api.getFilterModel() ?? {},
    groupBy,
  }
}

/**
 * Each person's named layouts of a table, saved on the server against the
 * signed-in (or acting-as) user. The view last used on a table opens again
 * next time, in this browser.
 */
export function useSavedViews(
  api: GridApi | null,
  slug: string | undefined,
  ready: boolean,
  /** Grouping is part of a view too */
  grouping: { groupBy: string | null; setGroupBy: (key: string | null) => void }
) {
  const { groupBy, setGroupBy } = grouping
  const actorId = useActorId()
  const queryClient = useQueryClient()
  const storageKey = `plm.gridView.${actorId}.${slug}`
  const { data: views = [], isSuccess } = useQuery({
    queryKey: ['views', slug, actorId],
    queryFn: () => listViews(slug!),
    enabled: !!slug,
  })
  const [activeId, setActiveId] = useState<string | null>(null)
  const [dirty, setDirty] = useState(false)
  const applying = useRef(false)
  const appliedFor = useRef<string | null>(null)

  const remember = useCallback(
    (id: string | null) => {
      setActiveId(id)
      try {
        if (id) localStorage.setItem(storageKey, id)
        else localStorage.removeItem(storageKey)
      } catch {
        // Storage disabled: the choice lasts for this page only
      }
    },
    [storageKey]
  )

  const apply = useCallback(
    (view: SavedView | null) => {
      if (!api) return
      applying.current = true
      if (view) {
        api.applyColumnState({
          state: view.state.columns as ColumnState[],
          applyOrder: true,
          // Columns added since the view was saved show, unsorted, at the end
          defaultState: { sort: null, hide: false },
        })
        api.setFilterModel(view.state.filter ?? null)
      } else {
        api.resetColumnState()
        api.setFilterModel(null)
      }
      setGroupBy(view?.state.groupBy ?? null)
      remember(view?.id ?? null)
      setDirty(false)
      // The default layout fits widths to the content once the rows are drawn
      setTimeout(() => {
        if (!view && !api.isDestroyed()) api.autoSizeAllColumns()
        applying.current = false
      }, 50)
    },
    [api, remember, setGroupBy]
  )

  // Open the table on the view used last time (or a fitted default layout)
  useEffect(() => {
    const key = `${actorId}.${slug}`
    if (!api || !ready || !isSuccess || appliedFor.current === key) return
    appliedFor.current = key
    let stored: string | null = null
    try {
      stored = localStorage.getItem(storageKey)
    } catch {
      stored = null
    }
    const view = views.find((v) => v.id === stored) ?? null
    setTimeout(() => apply(view), 0)
  }, [api, ready, isSuccess, views, actorId, slug, storageKey, apply])

  // Any layout change by hand makes the view "changed" until saved
  useEffect(() => {
    if (!api) return
    const mark = (e: object) => {
      if (applying.current || ('finished' in e && e.finished === false)) return
      setDirty(true)
    }
    LAYOUT_EVENTS.forEach((ev) => api.addEventListener(ev, mark))
    return () => {
      if (api.isDestroyed()) return
      LAYOUT_EVENTS.forEach((ev) => api.removeEventListener(ev, mark))
    }
  }, [api])

  const invalidate = () => queryClient.invalidateQueries({ queryKey: ['views', slug, actorId] })

  const saveAs = useMutation({
    mutationFn: (name: string) => createView(slug!, { name, state: captureState(api!, groupBy) }),
    onSuccess: (view) => {
      invalidate()
      remember(view.id)
      setDirty(false)
      toast.success(`Saved view "${view.name}"`)
    },
  })

  const overwrite = useMutation({
    mutationFn: (view: SavedView) =>
      updateView(slug!, view.id, { state: captureState(api!, groupBy) }),
    onSuccess: (view) => {
      invalidate()
      setDirty(false)
      toast.success(`Updated view "${view.name}"`)
    },
    onError: (e: Error) => toast.error(e.message),
  })

  const rename = useMutation({
    mutationFn: ({ view, name }: { view: SavedView; name: string }) =>
      updateView(slug!, view.id, { name }),
    onSuccess: () => invalidate(),
  })

  const remove = useMutation({
    mutationFn: (view: SavedView) => deleteView(slug!, view.id),
    onSuccess: (_, view) => {
      invalidate()
      if (view.id === activeId) remember(null)
      toast.success(`Deleted view "${view.name}"`)
    },
    onError: (e: Error) => toast.error(e.message),
  })

  return {
    views,
    active: views.find((v) => v.id === activeId) ?? null,
    dirty,
    /** A layout change the grid doesn't report itself (grouping) */
    markDirty: () => {
      if (!applying.current) setDirty(true)
    },
    apply,
    saveAs,
    overwrite,
    rename,
    remove,
  }
}

export type SavedViews = ReturnType<typeof useSavedViews>
