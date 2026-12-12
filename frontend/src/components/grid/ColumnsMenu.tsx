import { useEffect, useState } from 'react'
import type { Column, GridApi } from 'ag-grid-community'
import { Columns3, Pin, PinOff } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover'
import { cn } from '@/lib/utils'

interface ColumnsMenuProps {
  api: GridApi | null
  onAutoSize: () => void
}

/**
 * Show, hide and freeze columns. Community AG Grid has no columns tool panel,
 * so this small list stands in for it; dragging headers reorders and resizes.
 */
export function ColumnsMenu({ api, onAutoSize }: ColumnsMenuProps) {
  const [open, setOpen] = useState(false)
  const [columns, setColumns] = useState<Column[]>([])
  const [, setVersion] = useState(0)

  useEffect(() => {
    if (!api || !open) return
    const update = () => {
      setColumns((api.getAllGridColumns() ?? []).filter((c) => !c.getColId().startsWith('_')))
      setVersion((v) => v + 1)
    }
    update()
    const events = [
      'columnVisible',
      'columnPinned',
      'columnMoved',
      'displayedColumnsChanged',
    ] as const
    events.forEach((ev) => api.addEventListener(ev, update))
    return () => {
      if (api.isDestroyed()) return
      events.forEach((ev) => api.removeEventListener(ev, update))
    }
  }, [api, open])

  const hidden = columns.filter((c) => !c.isVisible()).length

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <Button variant="outline" size="sm" disabled={!api}>
          <Columns3 className="h-4 w-4 mr-1" />
          Columns
          {hidden > 0 && (
            <span className="ml-1 text-xs text-muted-foreground">({hidden} hidden)</span>
          )}
        </Button>
      </PopoverTrigger>
      <PopoverContent align="end" className="w-72 p-2">
        <p className="px-2 pb-2 text-xs text-muted-foreground">
          Untick to hide. Pin keeps a column in view while you scroll. Drag headers to reorder.
        </p>
        <div className="max-h-80 overflow-y-auto">
          {columns.map((col) => {
            const pinned = !!col.getPinned()
            const name = api?.getDisplayNameForColumn(col, null) || col.getColId()
            return (
              <div
                key={col.getColId()}
                className="flex items-center gap-2 px-2 py-1 rounded hover:bg-accent text-sm"
              >
                <label className="flex items-center gap-2 flex-1 min-w-0 cursor-pointer">
                  <input
                    type="checkbox"
                    checked={col.isVisible()}
                    onChange={(e) => api?.setColumnsVisible([col], e.target.checked)}
                  />
                  <span className="truncate">{name}</span>
                </label>
                <button
                  type="button"
                  title={pinned ? 'Unpin' : 'Pin to the left'}
                  className={cn(
                    'p-1 rounded hover:bg-background',
                    pinned ? 'text-info' : 'text-muted-foreground'
                  )}
                  onClick={() => api?.setColumnsPinned([col], pinned ? null : 'left')}
                >
                  {pinned ? <PinOff className="h-3.5 w-3.5" /> : <Pin className="h-3.5 w-3.5" />}
                </button>
              </div>
            )
          })}
        </div>
        <div className="border-t mt-2 pt-2 flex gap-2">
          <Button variant="ghost" size="sm" className="flex-1" onClick={onAutoSize}>
            Fit widths to content
          </Button>
        </div>
      </PopoverContent>
    </Popover>
  )
}
