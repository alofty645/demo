import { useQuery } from '@tanstack/react-query'
import { Link } from 'react-router-dom'
import { AlertTriangle, CheckCircle2, Gauge } from 'lucide-react'
import { getQuality } from '@/api/client'
import type { IssueKind, TableQuality } from '@/api/types'
import { ScrollArea } from '@/components/ui/scroll-area'
import { ISSUE_LABELS } from '@/lib/quality'
import { cn } from '@/lib/utils'

/** Health band for a clean percentage; always shown with an icon and words, never color alone. */
function band(pct: number) {
  if (pct >= 95)
    return { tone: 'text-success', bar: 'bg-success', label: 'Clean', Icon: CheckCircle2 }
  if (pct >= 80)
    return {
      tone: 'text-warning',
      bar: 'bg-warning',
      label: 'Needs a tidy-up',
      Icon: AlertTriangle,
    }
  return {
    tone: 'text-destructive',
    bar: 'bg-destructive',
    label: 'Needs attention',
    Icon: AlertTriangle,
  }
}

function formatPct(pct: number) {
  return `${Number.isInteger(pct) ? pct : pct.toFixed(1)}%`
}

/** One page: overall clean-record percentage, then a card per table with issue counts. */
export function QualityView() {
  const { data, isLoading, isError, error } = useQuery({
    queryKey: ['quality'],
    queryFn: getQuality,
  })

  if (isLoading) {
    return <div className="p-8 animate-pulse text-muted-foreground">Checking every record…</div>
  }
  if (isError || !data) {
    return (
      <div className="p-8 text-destructive">
        Couldn't load data quality: {(error as Error)?.message}
      </div>
    )
  }

  const total = data.tables.reduce((n, t) => n + t.record_count, 0)
  const clean = data.tables.reduce(
    (n, t) => n + Math.round((t.clean_pct / 100) * t.record_count),
    0
  )
  const overall = band(data.overall_clean_pct)
  // A table with no records has nothing to check; a "100% clean" card for it only adds noise
  const withRecords = data.tables.filter((t) => t.record_count > 0)
  const tables = [...(withRecords.length ? withRecords : data.tables)].sort(
    (a, b) => a.clean_pct - b.clean_pct || a.name.localeCompare(b.name)
  )

  return (
    <ScrollArea className="h-full">
      <div className="p-6 space-y-6 max-w-6xl">
        <div className="flex items-center gap-3">
          <Gauge className="h-5 w-5" />
          <h2 className="text-xl font-semibold">Data quality</h2>
          <span className="text-sm text-muted-foreground">
            Records that pass every rule on their table, checked live
          </span>
        </div>

        <div className="border rounded-xl p-6 flex items-center gap-8 bg-card">
          <div>
            <div className={cn('text-6xl font-semibold tabular-nums', overall.tone)}>
              {formatPct(data.overall_clean_pct)}
            </div>
            <div className="text-sm text-muted-foreground mt-1">clean records overall</div>
          </div>
          <div className="space-y-1 text-sm">
            <div className={cn('flex items-center gap-1.5 font-medium', overall.tone)}>
              <overall.Icon className="h-4 w-4" />
              {overall.label}
            </div>
            <div className="text-muted-foreground">
              {clean.toLocaleString()} of {total.toLocaleString()} records across {tables.length}{' '}
              tables
            </div>
          </div>
        </div>

        <div className="grid gap-4 md:grid-cols-2 xl:grid-cols-3">
          {tables.map((t) => (
            <TableCard key={t.slug} table={t} />
          ))}
        </div>
      </div>
    </ScrollArea>
  )
}

function TableCard({ table }: { table: TableQuality }) {
  const b = band(table.clean_pct)
  const issues = (Object.keys(ISSUE_LABELS) as IssueKind[]).filter((k) => table.counts[k] > 0)
  return (
    <div className="border rounded-xl p-4 bg-card space-y-3">
      <div className="flex items-baseline justify-between gap-2">
        <Link to={`/t/${table.slug}`} className="font-medium hover:underline truncate">
          {table.name}
        </Link>
        <span className="text-xs text-muted-foreground shrink-0">
          {table.record_count.toLocaleString()} records
        </span>
      </div>
      <div className="flex items-center gap-3">
        <span className={cn('text-3xl font-semibold tabular-nums', b.tone)}>
          {formatPct(table.clean_pct)}
        </span>
        <span className={cn('flex items-center gap-1 text-xs', b.tone)}>
          <b.Icon className="h-3.5 w-3.5" />
          {b.label}
        </span>
      </div>
      <div
        className="h-1.5 rounded-full bg-muted overflow-hidden"
        role="meter"
        aria-valuenow={table.clean_pct}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-label={`${table.name} clean records`}
      >
        <div
          className={cn('h-full rounded-full', b.bar)}
          style={{ width: `${table.clean_pct}%` }}
        />
      </div>
      {issues.length === 0 ? (
        <p className="text-sm text-muted-foreground">No issues found.</p>
      ) : (
        <ul className="text-sm space-y-1">
          {issues.map((kind) => (
            <li key={kind}>
              <Link
                to={`/t/${table.slug}?issue=${kind}`}
                className="flex justify-between gap-2 rounded px-1 -mx-1 hover:bg-accent"
              >
                <span>{ISSUE_LABELS[kind]}</span>
                <span className="tabular-nums font-medium">
                  {table.counts[kind].toLocaleString()}
                </span>
              </Link>
            </li>
          ))}
        </ul>
      )}
    </div>
  )
}
