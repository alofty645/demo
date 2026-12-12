import type { FieldChange, LinkRef, RevisionRef } from '@/api/types'
import { formatValue } from '@/lib/activity'
import { cn } from '@/lib/utils'

type Tone = 'removed' | 'added' | 'context'

interface DiffLine {
  tone: Tone
  text: string
}

function linkText(l: LinkRef) {
  return l.label && l.label !== l.item_code
    ? `${l.item_code} Rev ${l.revision}  ${l.label}`
    : `${l.item_code} Rev ${l.revision}`
}

/** One column's change as unified-diff lines: removed (−), added (+), unchanged context. */
function diffLines(change: FieldChange): DiffLine[] {
  if (change.kind === 'link') {
    const before = (change.before as LinkRef[]) ?? []
    const after = (change.after as LinkRef[]) ?? []
    const afterKey = new Map(after.map((l) => [l.item_code, l]))
    const beforeKey = new Map(before.map((l) => [l.item_code, l]))
    const lines: DiffLine[] = []
    for (const l of before) {
      const now = afterKey.get(l.item_code)
      if (!now) lines.push({ tone: 'removed', text: linkText(l) })
      else if (now.revision !== l.revision) {
        lines.push({ tone: 'removed', text: linkText(l) })
        lines.push({ tone: 'added', text: linkText(now) })
      } else lines.push({ tone: 'context', text: linkText(l) })
    }
    for (const l of after) {
      if (!beforeKey.has(l.item_code)) lines.push({ tone: 'added', text: linkText(l) })
    }
    return lines
  }
  const lines: DiffLine[] = []
  const empty = (v: unknown) => v === null || v === undefined || v === ''
  if (!empty(change.before)) lines.push({ tone: 'removed', text: formatValue(change.before) })
  if (!empty(change.after)) lines.push({ tone: 'added', text: formatValue(change.after) })
  return lines
}

function countTones(changes: FieldChange[]) {
  let added = 0
  let removed = 0
  for (const c of changes) {
    for (const l of diffLines(c)) {
      if (l.tone === 'added') added++
      if (l.tone === 'removed') removed++
    }
  }
  return { added, removed }
}

/**
 * Git-style diff of a record against its previous revision: one hunk per
 * changed column, removed lines in red with −, added lines in green with +.
 */
export function DiffView({
  changes,
  against,
  current,
  columnCount,
}: {
  changes: FieldChange[]
  against: RevisionRef | null
  current: RevisionRef
  columnCount: number
}) {
  const { added, removed } = countTones(changes)
  const unchanged = Math.max(0, columnCount - changes.length)
  return (
    <div className="rounded-md border overflow-hidden">
      <div className="px-3 py-2 bg-muted/60 border-b flex flex-wrap items-center gap-x-3 gap-y-1 text-sm">
        <span className="font-mono">
          {against ? (
            <>
              Rev {against.revision} <span className="text-muted-foreground">→</span> Rev{' '}
              {current.revision}
            </>
          ) : (
            <>New record, Rev {current.revision}</>
          )}
        </span>
        <span className="text-muted-foreground">
          {changes.length} {changes.length === 1 ? 'column' : 'columns'}{' '}
          {against ? `changed, ${unchanged} unchanged` : 'filled in'}
        </span>
        <span className="ml-auto font-mono text-xs">
          <span className="text-success">+{added}</span>{' '}
          <span className="text-destructive">−{removed}</span>
        </span>
      </div>
      {changes.length === 0 ? (
        <p className="p-4 text-sm text-muted-foreground">
          {against
            ? `No values differ from Rev ${against.revision}. Only the revision letter changes.`
            : 'This first revision has no values filled in yet.'}
        </p>
      ) : (
        <div className="font-mono text-[13px] leading-6">
          {changes.map((change) => (
            <div key={change.key} className="border-b last:border-0">
              <div className="px-3 py-0.5 bg-info/10 text-info text-xs flex gap-2">
                <span>@@</span>
                <span className="font-sans font-medium text-foreground">{change.name}</span>
                <span>@@</span>
                {change.kind === 'link' && (
                  <span className="font-sans text-muted-foreground">linked records</span>
                )}
              </div>
              {diffLines(change).map((line, i) => (
                <div
                  key={i}
                  className={cn(
                    'flex px-3 whitespace-pre-wrap break-words',
                    line.tone === 'removed' && 'bg-destructive/25',
                    line.tone === 'added' && 'bg-success/15'
                  )}
                >
                  <span
                    className={cn(
                      'w-5 shrink-0 select-none',
                      line.tone === 'removed' && 'text-destructive',
                      line.tone === 'added' && 'text-success',
                      line.tone === 'context' && 'text-muted-foreground'
                    )}
                    aria-hidden
                  >
                    {line.tone === 'removed' ? '−' : line.tone === 'added' ? '+' : ' '}
                  </span>
                  <span className="sr-only">
                    {line.tone === 'removed' ? 'Removed: ' : line.tone === 'added' ? 'Added: ' : ''}
                  </span>
                  <span className={cn(line.tone === 'context' && 'text-muted-foreground')}>
                    {line.text}
                  </span>
                </div>
              ))}
            </div>
          ))}
        </div>
      )}
    </div>
  )
}
