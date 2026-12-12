import { useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { Link, useParams } from 'react-router-dom'
import { ArrowLeft, Camera } from 'lucide-react'
import { compareBaseline, getBaseline } from '@/api/client'
import type {
  BaselineCompareRow,
  BaselineDetail,
  BaselineRowStatus,
  FieldDefinition,
  LinkRef,
} from '@/api/types'
import { Badge } from '@/components/ui/badge'
import { ScrollArea } from '@/components/ui/scroll-area'
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs'
import { LifecycleBadge } from '@/components/LifecycleBadge'
import { ChangeList } from '@/components/history/ChangeList'
import { formatValue } from '@/lib/activity'
import { cn, formatDate } from '@/lib/utils'
import { tableIcon } from '@/lib/tableIcons'

const STATUS: Record<
  BaselineRowStatus,
  { label: string; variant: 'warning' | 'success' | 'destructive' | 'outline' }
> = {
  changed: { label: 'Changed', variant: 'warning' },
  added: { label: 'Added since', variant: 'success' },
  removed: { label: 'No longer in table', variant: 'destructive' },
  unchanged: { label: 'Unchanged', variant: 'outline' },
}

/** One baseline: compare it with today, or look at the frozen records. */
export function BaselineView() {
  const { id } = useParams<{ id: string }>()
  const { data: baseline, isLoading } = useQuery({
    queryKey: ['baselines', id],
    queryFn: () => getBaseline(id!),
    enabled: !!id,
  })

  if (isLoading) return <div className="p-8 animate-pulse text-muted-foreground">Loading…</div>
  if (!baseline) return <div className="p-8 text-muted-foreground">Baseline not found</div>

  return (
    <div className="h-full flex flex-col">
      <div className="px-6 py-4 border-b shrink-0 space-y-1">
        <Link
          to="/baselines"
          className="text-xs text-muted-foreground hover:text-foreground inline-flex items-center gap-1"
        >
          <ArrowLeft className="h-3 w-3" /> All baselines
        </Link>
        <h2 className="text-lg font-semibold flex items-center gap-2">
          <Camera className="h-5 w-5" />
          {baseline.name}
          {baseline.tables.map((t) => (
            <Badge key={t.slug} variant="outline" className="text-xs font-normal">
              {t.name}
            </Badge>
          ))}
        </h2>
        {baseline.description && (
          <p className="text-sm text-muted-foreground">{baseline.description}</p>
        )}
        <p className="text-xs text-muted-foreground">
          {baseline.record_count} record{baseline.record_count === 1 ? '' : 's'}
          {baseline.scope === 'selection'
            ? ' picked from the table'
            : baseline.scope === 'tables'
              ? ` across ${baseline.tables.length} tables`
              : ', the whole table'}{' '}
          · saved by {baseline.created_by} · {formatDate(baseline.created_at)}
        </p>
      </div>

      <Tabs defaultValue="compare" className="flex-1 flex flex-col overflow-hidden">
        <TabsList className="mx-6 mt-3 w-fit">
          <TabsTrigger value="compare">Compare with today</TabsTrigger>
          <TabsTrigger value="snapshot">Records in the baseline</TabsTrigger>
        </TabsList>
        <TabsContent value="compare" className="flex-1 overflow-hidden">
          <CompareTab baseline={baseline} />
        </TabsContent>
        <TabsContent value="snapshot" className="flex-1 overflow-hidden">
          <SnapshotTab baseline={baseline} />
        </TabsContent>
      </Tabs>
    </div>
  )
}

function CompareTab({ baseline }: { baseline: BaselineDetail }) {
  const { data, isLoading } = useQuery({
    queryKey: ['baselines', baseline.id, 'compare'],
    queryFn: () => compareBaseline(baseline.id),
    // Records change under a baseline; always compare against now
    staleTime: 0,
  })
  const [shown, setShown] = useState<BaselineRowStatus | 'all'>('all')

  if (isLoading || !data) {
    return <p className="p-6 text-muted-foreground animate-pulse">Comparing every record…</p>
  }
  const statuses: BaselineRowStatus[] = ['changed', 'added', 'removed', 'unchanged']
  const rows = data.rows.filter(
    (r) => shown === r.status || (shown === 'all' && r.status !== 'unchanged')
  )
  const differences = data.counts.changed + data.counts.added + data.counts.removed

  return (
    <ScrollArea className="h-full">
      <div className="p-6 space-y-4 max-w-5xl">
        {data.tables.length > 1 && (
          <p className="text-sm text-muted-foreground">
            {data.tables
              .map((t) => {
                const d = t.counts.changed + t.counts.added + t.counts.removed
                return `${t.name}: ${d === 0 ? 'no differences' : d}`
              })
              .join(' · ')}
          </p>
        )}
        <div className="flex flex-wrap gap-2" role="group" aria-label="Show records">
          <FilterChip active={shown === 'all'} onClick={() => setShown('all')}>
            All differences ({differences})
          </FilterChip>
          {statuses
            .filter((s) => data.counts[s] > 0 || s === 'changed')
            .map((s) => (
              <FilterChip key={s} active={shown === s} onClick={() => setShown(s)}>
                {STATUS[s].label} ({data.counts[s]})
              </FilterChip>
            ))}
        </div>

        {rows.length === 0 ? (
          <p className="text-sm text-muted-foreground">
            {shown === 'all'
              ? 'Nothing has changed since this baseline was saved.'
              : 'No records here.'}
          </p>
        ) : (
          <div className="space-y-6">
            {data.tables.map((t) => {
              const tableRows = rows.filter((r) => r.type_slug === t.slug)
              if (tableRows.length === 0) return null
              const Icon = tableIcon(t.icon)
              const diff = t.counts.changed + t.counts.added + t.counts.removed
              return (
                <section key={t.slug} className="space-y-2" aria-label={t.name}>
                  {data.tables.length > 1 && (
                    <h3 className="flex items-center gap-2 text-sm font-medium">
                      <Icon className="h-4 w-4 text-muted-foreground" />
                      {t.name}
                      <span className="text-xs font-normal text-muted-foreground">
                        {diff === 0
                          ? 'no differences'
                          : `${diff} difference${diff === 1 ? '' : 's'}`}
                      </span>
                    </h3>
                  )}
                  {tableRows.map((row) => (
                    <CompareRowCard key={row.item_code} row={row} slug={t.slug} />
                  ))}
                </section>
              )
            })}
          </div>
        )}
      </div>
    </ScrollArea>
  )
}

function FilterChip({
  active,
  onClick,
  children,
}: {
  active: boolean
  onClick: () => void
  children: React.ReactNode
}) {
  return (
    <button
      type="button"
      aria-pressed={active}
      onClick={onClick}
      className={cn(
        'rounded-full border px-3 py-1 text-sm',
        active ? 'border-primary bg-primary/10 text-foreground' : 'text-muted-foreground'
      )}
    >
      {children}
    </button>
  )
}

function CompareRowCard({ row, slug }: { row: BaselineCompareRow; slug: string }) {
  const openId = row.current?.item_id ?? row.baseline?.item_id
  const revised = row.baseline && row.current && row.baseline.revision !== row.current.revision
  // Show "then → now" only when the revision or its state moved
  const moved =
    !row.baseline ||
    (!!row.current && (revised || row.baseline.lifecycle_state !== row.current.lifecycle_state))
  return (
    <div className="rounded-md border p-3 space-y-2">
      <div className="flex flex-wrap items-center gap-2 text-sm">
        <Link
          to={`/t/${slug}?item=${openId}`}
          className="font-mono font-medium text-primary hover:underline"
        >
          {row.item_code}
        </Link>
        <span className="text-muted-foreground">{row.label}</span>
        <Badge variant={STATUS[row.status].variant} className="text-xs">
          {STATUS[row.status].label}
        </Badge>
        <span className="ml-auto flex items-center gap-1.5 text-xs text-muted-foreground">
          {row.baseline && (
            <>
              Rev {row.baseline.revision}
              <LifecycleBadge state={row.baseline.lifecycle_state} />
            </>
          )}
          {row.baseline && row.current && moved && <span>→</span>}
          {row.current && moved && (
            <>
              <span className={cn(revised && 'text-foreground font-medium')}>
                Rev {row.current.revision}
              </span>
              <LifecycleBadge state={row.current.lifecycle_state} />
            </>
          )}
        </span>
      </div>
      {row.status === 'changed' &&
        (row.changes.length > 0 ? (
          <ChangeList changes={row.changes} beforeLabel="In baseline" afterLabel="Now" />
        ) : (
          <p className="text-xs text-muted-foreground">
            New revision, same values and links as in the baseline.
          </p>
        ))}
    </div>
  )
}

function linkCell(value: LinkRef[] | undefined) {
  if (!value || value.length === 0) return '—'
  return value.map((l) => `${l.item_code} Rev ${l.revision}`).join(', ')
}

function SnapshotTab({ baseline }: { baseline: BaselineDetail }) {
  return (
    <ScrollArea className="h-full">
      <div className="p-6 space-y-8">
        {baseline.tables.map((t) => {
          const fields: FieldDefinition[] = (
            baseline.columns.find((c) => c.slug === t.slug)?.fields ?? []
          ).filter((f) => f.data_type !== 'lookup')
          const entries = baseline.entries.filter((e) => e.type_slug === t.slug)
          const Icon = tableIcon(t.icon)
          return (
            <section key={t.slug} aria-label={t.name}>
              {baseline.tables.length > 1 && (
                <h3 className="flex items-center gap-2 text-sm font-medium mb-2">
                  <Icon className="h-4 w-4 text-muted-foreground" />
                  {t.name}
                  <span className="text-xs font-normal text-muted-foreground">
                    {entries.length} records
                  </span>
                </h3>
              )}
              <table className="text-sm border-collapse">
                <thead>
                  <tr className="text-left text-xs text-muted-foreground border-b">
                    <th className="py-2 pr-4 font-medium">ID</th>
                    <th className="py-2 pr-4 font-medium">Rev</th>
                    <th className="py-2 pr-4 font-medium">State</th>
                    {fields.map((f) => (
                      <th key={f.key} className="py-2 pr-4 font-medium whitespace-nowrap">
                        {f.name}
                      </th>
                    ))}
                  </tr>
                </thead>
                <tbody>
                  {entries.map((e) => (
                    <tr key={e.item_id} className="border-b last:border-0">
                      <td className="py-1.5 pr-4 font-mono">
                        <Link
                          to={`/t/${t.slug}?view=table&item=${e.item_id}`}
                          className="text-primary hover:underline"
                        >
                          {e.item_code}
                        </Link>
                      </td>
                      <td className="py-1.5 pr-4">{e.revision}</td>
                      <td className="py-1.5 pr-4">
                        <LifecycleBadge state={e.lifecycle_state} />
                      </td>
                      {fields.map((f) => (
                        <td key={f.key} className="py-1.5 pr-4 whitespace-nowrap">
                          {f.data_type === 'record_link'
                            ? linkCell(e.links[f.key])
                            : formatValue(e.properties[f.key])}
                        </td>
                      ))}
                    </tr>
                  ))}
                </tbody>
              </table>
            </section>
          )
        })}
      </div>
    </ScrollArea>
  )
}
