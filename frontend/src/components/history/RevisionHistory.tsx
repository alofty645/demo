import { useEffect, useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { GitCompare } from 'lucide-react'
import { compareRevisions, getItemRevisions } from '@/api/client'
import type { RevisionHistoryEntry } from '@/api/types'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { LifecycleBadge } from '@/components/LifecycleBadge'
import { ChangeList } from '@/components/history/ChangeList'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { formatDate, cn } from '@/lib/utils'

/**
 * Every revision of a record (who started it, who released it) and a
 * column-by-column compare of any two of them.
 */
export function RevisionHistory({
  itemId,
  onOpenRevision,
}: {
  itemId: string
  onOpenRevision: (id: string) => void
}) {
  const { data: revisions = [], isLoading } = useQuery({
    queryKey: ['itemRevisions', itemId],
    queryFn: () => getItemRevisions(itemId),
    staleTime: 0,
  })
  const [pair, setPair] = useState<{ from: string; to: string } | null>(null)

  // Default compare: the revision before the open one against the open one
  useEffect(() => {
    const i = revisions.findIndex((r) => r.id === itemId)
    if (i > 0) setPair({ from: revisions[i - 1].id, to: revisions[i].id })
    else if (revisions.length > 1) setPair({ from: revisions[0].id, to: revisions[1].id })
    else setPair(null)
  }, [revisions, itemId])

  const { data: compare, isFetching } = useQuery({
    queryKey: ['revisionCompare', pair?.from, pair?.to],
    queryFn: () => compareRevisions(pair!.from, pair!.to),
    enabled: !!pair,
    staleTime: 0,
  })

  if (isLoading) return <p className="text-sm text-muted-foreground py-4">Loading revisions…</p>

  const rev = (id: string) => revisions.find((r) => r.id === id)
  const newestFirst = [...revisions].reverse()

  return (
    <div className="space-y-4 py-4">
      <div className="space-y-2">
        {newestFirst.map((r, idx) => {
          const previous = newestFirst[idx + 1]
          return (
            <RevisionCard
              key={r.id}
              entry={r}
              isOpen={r.id === itemId}
              previousRevision={previous?.revision}
              onOpen={() => onOpenRevision(r.id)}
              onCompare={previous ? () => setPair({ from: previous.id, to: r.id }) : undefined}
            />
          )
        })}
      </div>

      {revisions.length < 2 ? (
        <p className="text-sm text-muted-foreground">
          Only one revision so far. Edits to this Draft are listed in the Audit tab; once it is
          released and revised, you can compare revisions here.
        </p>
      ) : (
        pair && (
          <div className="rounded-md border p-3 space-y-3">
            <div className="flex items-center gap-2 text-sm">
              <GitCompare className="h-4 w-4 text-muted-foreground" />
              <span className="font-medium">Compare</span>
              <RevisionSelect
                revisions={revisions}
                value={pair.from}
                onChange={(from) => setPair({ ...pair, from })}
                label="From revision"
              />
              <span className="text-muted-foreground">→</span>
              <RevisionSelect
                revisions={revisions}
                value={pair.to}
                onChange={(to) => setPair({ ...pair, to })}
                label="To revision"
              />
            </div>
            {compare && !isFetching ? (
              <ChangeList
                changes={compare.changes}
                beforeLabel={`Rev ${rev(pair.from)?.revision ?? ''}`}
                afterLabel={`Rev ${rev(pair.to)?.revision ?? ''}`}
                empty={
                  pair.from === pair.to
                    ? 'Pick two different revisions to compare.'
                    : 'Same values and links in both revisions.'
                }
              />
            ) : (
              <p className="text-sm text-muted-foreground animate-pulse">Comparing…</p>
            )}
          </div>
        )
      )}
    </div>
  )
}

function RevisionSelect({
  revisions,
  value,
  onChange,
  label,
}: {
  revisions: RevisionHistoryEntry[]
  value: string
  onChange: (id: string) => void
  label: string
}) {
  return (
    <Select value={value} onValueChange={onChange}>
      <SelectTrigger className="w-24 h-7" aria-label={label}>
        <SelectValue />
      </SelectTrigger>
      <SelectContent>
        {revisions.map((r) => (
          <SelectItem key={r.id} value={r.id}>
            Rev {r.revision}
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  )
}

function RevisionCard({
  entry,
  isOpen,
  previousRevision,
  onOpen,
  onCompare,
}: {
  entry: RevisionHistoryEntry
  isOpen: boolean
  previousRevision?: string
  onOpen: () => void
  onCompare?: () => void
}) {
  const n = entry.changes_from_previous
  return (
    <div
      className={cn(
        'rounded-md border p-3 text-sm space-y-1',
        isOpen ? 'border-primary/60 bg-primary/5' : 'bg-muted/30'
      )}
    >
      <div className="flex items-center gap-2">
        <Badge variant="outline" className="font-mono">
          Rev {entry.revision}
        </Badge>
        <LifecycleBadge state={entry.lifecycle_state} />
        {isOpen && <span className="text-xs text-muted-foreground">open now</span>}
        <div className="ml-auto flex gap-1">
          {!isOpen && (
            <Button variant="ghost" size="sm" className="h-7" onClick={onOpen}>
              Open
            </Button>
          )}
          {onCompare && (
            <Button variant="ghost" size="sm" className="h-7" onClick={onCompare}>
              Compare with Rev {previousRevision}
            </Button>
          )}
        </div>
      </div>
      <p className="text-xs text-muted-foreground">
        Started by <span className="text-foreground">{entry.created_by}</span> ·{' '}
        {formatDate(entry.created_at)}
      </p>
      {entry.released_by && entry.released_at && (
        <p className="text-xs text-muted-foreground">
          Released by <span className="text-foreground">{entry.released_by}</span> ·{' '}
          {formatDate(entry.released_at)}
        </p>
      )}
      {n !== null && (
        <p className="text-xs text-muted-foreground">
          {n === 0
            ? `Same values as Rev ${previousRevision}`
            : `${n} column${n === 1 ? '' : 's'} changed from Rev ${previousRevision}`}
        </p>
      )}
    </div>
  )
}
