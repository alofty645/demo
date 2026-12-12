import { useEffect, useMemo, useState } from 'react'
import type { GridApi, IRowNode } from 'ag-grid-community'
import { Search } from 'lucide-react'
import type { FieldDefinition, HydratedItem } from '@/api/types'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { isLocked } from '@/lib/lifecycle'
import type { CellWrite } from './useCellHistory'
import { isGroupRow } from './grouping'

/** Column types find and replace can change. */
const SEARCHABLE = ['text', 'enum']

export interface Match {
  node: IRowNode<HydratedItem>
  field: FieldDefinition
  before: string
  after: string
  locked: boolean
}

interface Options {
  find: string
  replace: string
  column: string
  matchCase: boolean
  wholeCell: boolean
}

function escapeRegExp(s: string) {
  return s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
}

/** Every matching cell among the records the grid shows, top to bottom. */
function findMatches(api: GridApi, fields: FieldDefinition[], o: Options): Match[] {
  if (!o.find) return []
  const cols = fields.filter(
    (f) => SEARCHABLE.includes(f.data_type) && (o.column === '' || o.column === f.key)
  )
  const re = new RegExp(
    o.wholeCell ? `^${escapeRegExp(o.find)}$` : escapeRegExp(o.find),
    o.matchCase ? 'g' : 'gi'
  )
  const out: Match[] = []
  api.forEachNodeAfterFilterAndSort((node) => {
    const data = node.data as HydratedItem | undefined
    if (!data || isGroupRow(data)) return
    for (const field of cols) {
      const v = data.properties?.[field.key]
      if (typeof v !== 'string' || v === '') continue
      re.lastIndex = 0
      if (!re.test(v)) continue
      re.lastIndex = 0
      // Replacement text is literal: "$1" stays "$1"
      const after = v.replace(re, () => o.replace)
      out.push({
        node: node as IRowNode<HydratedItem>,
        field,
        before: v,
        after,
        locked: isLocked(data.lifecycle_state),
      })
    }
  })
  return out
}

interface FindReplaceDialogProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  api: GridApi | null
  fields: FieldDefinition[]
  /** Saves through the grid's normal path (rules, locks, undo) */
  onReplace: (writes: CellWrite[], label: string) => Promise<boolean>
  /** Focus and select one match in the grid */
  onReveal: (match: Match) => void
  startInReplace: boolean
}

/**
 * Ctrl+F / Ctrl+H. Searches the text and choice columns of the records the
 * grid shows (so column filters narrow it). Replace all saves every change in
 * one all-or-nothing request: column rules still apply, locked records are
 * skipped, and Ctrl+Z undoes it.
 */
export function FindReplaceDialog({
  open,
  onOpenChange,
  api,
  fields,
  onReplace,
  onReveal,
  startInReplace,
}: FindReplaceDialogProps) {
  const [find, setFind] = useState('')
  const [replace, setReplace] = useState('')
  const [column, setColumn] = useState('')
  const [matchCase, setMatchCase] = useState(false)
  const [wholeCell, setWholeCell] = useState(false)
  const [cursor, setCursor] = useState(-1)
  const [showReplace, setShowReplace] = useState(startInReplace)
  const [busy, setBusy] = useState(false)
  const [version, setVersion] = useState(0)

  useEffect(() => {
    if (open) {
      setShowReplace(startInReplace)
      setCursor(-1)
      setVersion((v) => v + 1)
    }
  }, [open, startInReplace])

  const searchable = fields.filter((f) => SEARCHABLE.includes(f.data_type))
  const matches = useMemo(
    () =>
      api && open ? findMatches(api, fields, { find, replace, column, matchCase, wholeCell }) : [],
    // `version` re-runs the search after a replace
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [api, open, fields, find, replace, column, matchCase, wholeCell, version]
  )
  const editable = matches.filter((m) => !m.locked)
  const records = new Set(matches.map((m) => m.node.data?.id)).size

  const next = () => {
    if (matches.length === 0) return
    const i = (cursor + 1) % matches.length
    setCursor(i)
    onReveal(matches[i])
  }

  const replaceAll = async () => {
    if (editable.length === 0) return
    setBusy(true)
    const writes = editable.map((m) => ({ id: m.node.data!.id, key: m.field.key, after: m.after }))
    const n = writes.length
    const ok = await onReplace(
      writes,
      `Replace "${find}" with "${replace}" in ${n} cell${n === 1 ? '' : 's'}`
    )
    setBusy(false)
    if (ok) {
      setCursor(-1)
      setTimeout(() => setVersion((v) => v + 1), 300)
    }
  }

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="max-w-md" onOpenAutoFocus={(e) => e.preventDefault()}>
        <DialogHeader>
          <DialogTitle>{showReplace ? 'Find and replace' : 'Find'}</DialogTitle>
          <DialogDescription>
            Searches the text and choice columns of the records shown in the grid.
          </DialogDescription>
        </DialogHeader>
        <form
          className="space-y-3"
          onSubmit={(e) => {
            e.preventDefault()
            next()
          }}
        >
          <div className="grid gap-1.5">
            <Label htmlFor="find-text">Find</Label>
            <Input
              id="find-text"
              autoFocus
              value={find}
              onChange={(e) => {
                setFind(e.target.value)
                setCursor(-1)
              }}
            />
          </div>
          {showReplace && (
            <div className="grid gap-1.5">
              <Label htmlFor="replace-text">Replace with</Label>
              <Input
                id="replace-text"
                value={replace}
                onChange={(e) => setReplace(e.target.value)}
              />
            </div>
          )}
          <div className="flex flex-wrap items-center gap-x-4 gap-y-2 text-sm">
            <select
              aria-label="Columns to search"
              className="h-8 rounded-md border border-input bg-transparent px-2 text-sm"
              value={column}
              onChange={(e) => setColumn(e.target.value)}
            >
              <option value="">All text columns</option>
              {searchable.map((f) => (
                <option key={f.key} value={f.key}>
                  {f.name}
                </option>
              ))}
            </select>
            <label className="flex items-center gap-1.5">
              <input
                type="checkbox"
                checked={matchCase}
                onChange={(e) => setMatchCase(e.target.checked)}
              />
              Match case
            </label>
            <label className="flex items-center gap-1.5">
              <input
                type="checkbox"
                checked={wholeCell}
                onChange={(e) => setWholeCell(e.target.checked)}
              />
              Whole cell
            </label>
          </div>
          <p className="text-sm text-muted-foreground" data-testid="find-summary">
            {!find
              ? 'Type something to find.'
              : matches.length === 0
                ? 'No matches.'
                : `${matches.length} match${matches.length === 1 ? '' : 'es'} in ${records} record${records === 1 ? '' : 's'}` +
                  (cursor >= 0 ? ` · showing ${cursor + 1}` : '') +
                  (matches.length > editable.length
                    ? ` · ${matches.length - editable.length} in locked records (left alone)`
                    : '')}
          </p>
          {showReplace && editable.length > 0 && (
            <ul className="max-h-36 overflow-y-auto rounded border text-xs divide-y">
              {editable.slice(0, 50).map((m, i) => (
                <li key={i} className="px-2 py-1 flex gap-2">
                  <span className="font-mono text-muted-foreground shrink-0">
                    {m.node.data?.item_code}
                  </span>
                  <span className="truncate">
                    <span className="line-through text-muted-foreground">{m.before}</span> →{' '}
                    {m.after || <em>(blank)</em>}
                  </span>
                </li>
              ))}
            </ul>
          )}
          <DialogFooter className="gap-2 sm:justify-between">
            {!showReplace ? (
              <Button type="button" variant="ghost" size="sm" onClick={() => setShowReplace(true)}>
                Replace…
              </Button>
            ) : (
              <span />
            )}
            <div className="flex gap-2">
              <Button type="submit" variant="outline" disabled={matches.length === 0}>
                <Search className="h-4 w-4 mr-1" />
                Find next
              </Button>
              {showReplace && (
                <Button type="button" onClick={replaceAll} disabled={busy || editable.length === 0}>
                  Replace all ({editable.length})
                </Button>
              )}
            </div>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}
