import type { FieldChange, LinkRef } from '@/api/types'
import { formatValue } from '@/lib/activity'
import { cn } from '@/lib/utils'

function linkText(l: LinkRef) {
  return l.label && l.label !== l.item_code
    ? `${l.item_code} Rev ${l.revision} (${l.label})`
    : `${l.item_code} Rev ${l.revision}`
}

/** Link column change: what was removed, added, or moved to another revision. */
function LinkDiff({ before, after }: { before: LinkRef[]; after: LinkRef[] }) {
  const afterCodes = new Map(after.map((l) => [l.item_code, l]))
  const beforeCodes = new Map(before.map((l) => [l.item_code, l]))
  const lines: { text: string; tone: 'removed' | 'added' | 'moved' }[] = []
  for (const l of before) {
    const now = afterCodes.get(l.item_code)
    if (!now) lines.push({ text: linkText(l), tone: 'removed' })
    else if (now.revision !== l.revision)
      lines.push({
        text: `${l.item_code} Rev ${l.revision} → Rev ${now.revision}`,
        tone: 'moved',
      })
  }
  for (const l of after) {
    if (!beforeCodes.has(l.item_code)) lines.push({ text: linkText(l), tone: 'added' })
  }
  if (lines.length === 0) {
    // Same records, new order
    return (
      <span className="text-muted-foreground">Reordered: {after.map(linkText).join(', ')}</span>
    )
  }
  return (
    <ul className="space-y-0.5">
      {lines.map((line) => (
        <li
          key={line.text}
          className={cn(
            line.tone === 'removed' && 'text-destructive line-through',
            line.tone === 'added' && 'text-success'
          )}
        >
          {line.tone === 'removed' ? '− ' : line.tone === 'added' ? '+ ' : '↻ '}
          {line.text}
        </li>
      ))}
    </ul>
  )
}

/** Column-by-column changes between two snapshots of a record. */
export function ChangeList({
  changes,
  beforeLabel = 'Before',
  afterLabel = 'After',
  empty = 'No changes to any column.',
}: {
  changes: FieldChange[]
  beforeLabel?: string
  afterLabel?: string
  empty?: string
}) {
  if (changes.length === 0) {
    return <p className="text-sm text-muted-foreground">{empty}</p>
  }
  return (
    <table className="w-full text-sm table-fixed">
      <thead>
        <tr className="text-left text-xs text-muted-foreground border-b">
          <th className="py-1 pr-2 font-medium w-1/4">Column</th>
          <th className="py-1 pr-2 font-medium w-[37.5%]">{beforeLabel}</th>
          <th className="py-1 font-medium">{afterLabel}</th>
        </tr>
      </thead>
      <tbody>
        {changes.map((c) => (
          <tr key={c.key} className="border-b last:border-0 align-top">
            <td className="py-1.5 pr-2 font-medium break-words">{c.name}</td>
            {c.kind === 'link' ? (
              <td className="py-1.5" colSpan={2}>
                <LinkDiff before={c.before as LinkRef[]} after={c.after as LinkRef[]} />
              </td>
            ) : (
              <>
                <td className="py-1.5 pr-2 text-muted-foreground line-through decoration-destructive/60">
                  {formatValue(c.before)}
                </td>
                <td className="py-1.5 font-medium">{formatValue(c.after)}</td>
              </>
            )}
          </tr>
        ))}
      </tbody>
    </table>
  )
}
