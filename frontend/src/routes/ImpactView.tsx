import { useEffect, useMemo, useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { useNavigate, useSearchParams } from 'react-router-dom'
import { AlertTriangle, ArrowLeft, Download, Network, Radar, Search } from 'lucide-react'
import { getImpact, listChangeNotices, search } from '@/api/client'
import type { Impact, ImpactRecord, SearchResult } from '@/api/types'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { LifecycleBadge } from '@/components/LifecycleBadge'
import { WindchillMark } from '@/components/windchill/WindchillMark'
import { downloadCsv, fileName } from '@/lib/chartExport'
import { tableIcon } from '@/lib/tableIcons'
import { cn } from '@/lib/utils'

const DEPTHS = [1, 2, 3, 4, 6]

/**
 * Impact view: pick a record or a Windchill change notice and see everything
 * that depends on it, one column per link away from the change. Read only.
 * `?focus=<record id>` or `?cn=<change notice number>`, optional `&depth=`.
 */
export function ImpactView() {
  const [searchParams, setSearchParams] = useSearchParams()
  const focus = searchParams.get('focus')
  const cnParam = searchParams.get('cn')
  const depth = Number(searchParams.get('depth')) || 6

  const {
    data: impact,
    isLoading,
    error,
  } = useQuery({
    queryKey: ['impact', focus, cnParam, depth],
    queryFn: () => getImpact(focus ? { focus } : { changeNotice: cnParam! }, depth),
    enabled: !!(focus || cnParam),
  })

  if (!focus && !cnParam) return <Picker />

  const setDepth = (d: number) => {
    const next = new URLSearchParams(searchParams)
    next.set('depth', String(d))
    setSearchParams(next)
  }

  return (
    <div className="h-full flex flex-col">
      <div className="px-6 py-4 border-b flex items-center justify-between gap-4 shrink-0">
        <div className="min-w-0">
          <h2 className="text-lg font-semibold flex items-center gap-2">
            <Radar className="h-5 w-5" />
            Impact of {impact ? <SourceTitle impact={impact} /> : (cnParam ?? 'a change')}
          </h2>
          <p className="text-sm text-muted-foreground">
            Everything that links to the change, directly or through other records
          </p>
        </div>
        <div className="flex items-center gap-2 shrink-0">
          <span className="text-sm text-muted-foreground">Links back</span>
          <div className="flex rounded-md border overflow-hidden">
            {DEPTHS.map((d) => (
              <button
                key={d}
                onClick={() => setDepth(d)}
                className={cn(
                  'px-2.5 h-8 text-sm border-l first:border-l-0',
                  d === depth ? 'bg-primary text-primary-foreground' : 'hover:bg-muted'
                )}
              >
                {d === 6 ? 'All' : d}
              </button>
            ))}
          </div>
          {impact && (
            <Button
              variant="outline"
              size="sm"
              onClick={() => exportCsv(impact)}
              title="Download every affected record as CSV"
            >
              <Download className="h-3.5 w-3.5 mr-1" />
              CSV
            </Button>
          )}
          <Button variant="outline" size="sm" onClick={() => setSearchParams({})}>
            <ArrowLeft className="h-3.5 w-3.5 mr-1" />
            Pick another
          </Button>
        </div>
      </div>
      {isLoading && <p className="p-6 text-muted-foreground animate-pulse">Following links…</p>}
      {error && <p className="p-6 text-destructive-foreground">{(error as Error).message}</p>}
      {impact && <ImpactBody impact={impact} />}
    </div>
  )
}

function SourceTitle({ impact }: { impact: Impact }) {
  const { source } = impact
  if (source.kind === 'change_notice') {
    return (
      <span className="flex items-center gap-2 min-w-0">
        change notice <span className="font-mono">{source.number}</span>
        {source.record && source.record.label !== source.number && (
          <span className="font-normal text-muted-foreground truncate">{source.record.label}</span>
        )}
        <WindchillMark />
      </span>
    )
  }
  const r = source.record!
  return (
    <span className="flex items-center gap-2 min-w-0">
      <span className="font-mono">{r.item_code}</span>
      <span className="font-normal text-muted-foreground truncate">{r.label}</span>
      {r.is_external && <WindchillMark />}
    </span>
  )
}

function ImpactBody({ impact }: { impact: Impact }) {
  const navigate = useNavigate()
  const [hidden, setHidden] = useState<Set<string>>(new Set())
  const [selectedId, setSelectedId] = useState<string | null>(null)
  useEffect(() => setSelectedId(null), [impact])

  const byId = useMemo(
    () => new Map([...impact.changed, ...impact.records].map((r) => [r.id, r])),
    [impact]
  )
  // The selected record and the chain of records back to the change
  const chain = useMemo(() => {
    const ids: string[] = []
    let r = selectedId ? byId.get(selectedId) : undefined
    while (r) {
      ids.push(r.id)
      r = r.via ? byId.get(r.via.target_id) : undefined
    }
    return ids
  }, [selectedId, byId])
  const onChain = new Set(chain)

  const columns: { title: string; records: ImpactRecord[] }[] = [
    {
      title: impact.source.kind === 'change_notice' ? 'Changed in Windchill' : 'Changed',
      records: impact.changed,
    },
    ...impact.counts.by_distance.map((_, i) => ({
      title: i === 0 ? 'Link to it directly' : `${i + 1} links away`,
      records: impact.records.filter((r) => r.distance === i + 1 && !hidden.has(r.type_slug)),
    })),
  ]
  const open = (r: ImpactRecord) => navigate(`/t/${r.type_slug}?item=${r.id}`)
  const selected = selectedId ? byId.get(selectedId) : undefined
  const mapTarget = impact.source.record?.id ?? impact.changed[0]?.id

  return (
    <div className="flex-1 flex flex-col overflow-hidden">
      <div className="px-6 py-4 border-b space-y-3 shrink-0">
        <div className="grid grid-cols-2 md:grid-cols-4 gap-3">
          <Tile label="Records affected" value={impact.counts.total} />
          <Tile
            label="Released"
            value={impact.counts.released}
            hint="Would need a new revision to change"
          />
          <Tile
            label="In review"
            value={impact.counts.in_review}
            hint="Approval decisions in flight"
            tone={impact.counts.in_review > 0 ? 'warning' : undefined}
          />
          <Tile
            label="Already flagged"
            value={impact.counts.suspect}
            hint="Reached over a suspect link"
            tone={impact.counts.suspect > 0 ? 'warning' : undefined}
          />
        </div>
        <div className="flex items-center gap-2 flex-wrap">
          {impact.tables.map((t) => {
            const Icon = tableIcon(t.icon)
            const off = hidden.has(t.slug)
            return (
              <button
                key={t.slug}
                onClick={() =>
                  setHidden((h) => {
                    const next = new Set(h)
                    if (off) next.delete(t.slug)
                    else next.add(t.slug)
                    return next
                  })
                }
                className={cn(
                  'flex items-center gap-1.5 rounded-full border px-3 h-7 text-sm',
                  off ? 'opacity-40 line-through' : 'hover:bg-muted'
                )}
                title={off ? 'Show this table' : 'Hide this table'}
              >
                <Icon className="h-3.5 w-3.5" />
                {t.name}
                <span className="text-muted-foreground">{t.count}</span>
              </button>
            )
          })}
          {mapTarget && (
            <Button
              variant="ghost"
              size="sm"
              className="ml-auto h-7"
              onClick={() => navigate(`/graph?focus=${mapTarget}`)}
            >
              <Network className="h-3.5 w-3.5 mr-1" />
              Show on map
            </Button>
          )}
        </div>
        {impact.truncated && (
          <p className="text-sm text-warning">
            Only the first {impact.records.length} records are listed.
          </p>
        )}
      </div>

      {impact.changed.length === 0 ? (
        <p className="m-6 text-sm text-muted-foreground">
          No Windchill records here have {impact.source.number} as their latest change notice yet.
        </p>
      ) : impact.counts.total === 0 ? (
        <p className="m-6 rounded-md border border-dashed p-8 text-center text-sm text-muted-foreground">
          Nothing links to this record, so changing it affects no other records.
        </p>
      ) : (
        <div className="flex-1 overflow-auto">
          <div
            className="grid gap-4 p-6 items-start"
            style={{ gridTemplateColumns: `repeat(${columns.length}, minmax(12.5rem, 1fr))` }}
          >
            {columns.map((col, i) => (
              <div key={i} className="min-w-0">
                <div className="mb-2 flex items-baseline justify-between text-sm">
                  <span className="font-medium">{col.title}</span>
                  <span className="text-muted-foreground">{col.records.length}</span>
                </div>
                <div className="space-y-1.5">
                  {groupByTable(col.records).map(([table, rows]) => (
                    <div key={table} className="space-y-1">
                      <p className="text-xs uppercase text-muted-foreground pt-1">{table}</p>
                      {rows.map((r) => (
                        <RecordCard
                          key={r.id}
                          record={r}
                          selected={r.id === selectedId}
                          onChain={onChain.has(r.id)}
                          dimmed={chain.length > 0 && !onChain.has(r.id)}
                          onClick={() => setSelectedId(r.id === selectedId ? null : r.id)}
                          onOpen={() => open(r)}
                        />
                      ))}
                    </div>
                  ))}
                </div>
              </div>
            ))}
          </div>
        </div>
      )}

      {selected && (
        <div className="border-t px-6 py-3 flex items-center gap-3 text-sm shrink-0 bg-card">
          <span className="text-muted-foreground shrink-0">Why it&apos;s affected:</span>
          <span className="flex items-center gap-1.5 flex-wrap min-w-0">
            {chain.map((id, i) => {
              const r = byId.get(id)!
              return (
                <span key={id} className="flex items-center gap-1.5">
                  {i > 0 && (
                    <span className="text-muted-foreground">
                      links via{' '}
                      <span className="italic">{byId.get(chain[i - 1])!.via?.field_name}</span> to
                    </span>
                  )}
                  <span className="font-mono">{r.item_code}</span>
                  <span className="text-muted-foreground">({r.type_name})</span>
                </span>
              )
            })}
          </span>
          {selected.via_count > 1 && (
            <span className="text-muted-foreground shrink-0">
              and {selected.via_count - 1} other path{selected.via_count > 2 ? 's' : ''}
            </span>
          )}
          <Button
            size="sm"
            variant="outline"
            className="ml-auto shrink-0"
            onClick={() => open(selected)}
          >
            Open record
          </Button>
        </div>
      )}
    </div>
  )
}

function RecordCard({
  record: r,
  selected,
  onChain,
  dimmed,
  onClick,
  onOpen,
}: {
  record: ImpactRecord
  selected: boolean
  onChain: boolean
  dimmed: boolean
  onClick: () => void
  onOpen: () => void
}) {
  const suspect = r.via?.is_suspect
  return (
    <div
      role="button"
      tabIndex={0}
      onClick={onClick}
      onDoubleClick={onOpen}
      onKeyDown={(e) => {
        if (e.key === 'Enter') onOpen()
      }}
      className={cn(
        'rounded-md border bg-card px-2.5 py-1.5 cursor-pointer transition-opacity',
        selected ? 'ring-2 ring-primary' : onChain ? 'border-primary' : 'hover:bg-muted',
        dimmed && 'opacity-40'
      )}
      title="Click to see why it's affected, double-click to open"
    >
      <div className="flex items-center gap-1.5 whitespace-nowrap">
        <span className="font-mono text-sm">{r.item_code}</span>
        <span className="text-xs text-muted-foreground">Rev {r.revision}</span>
        {suspect && (
          <AlertTriangle
            className="h-3.5 w-3.5 text-warning"
            aria-label="Its link is already flagged suspect"
          />
        )}
        <span className="ml-auto">
          {r.is_external ? <WindchillMark /> : <LifecycleBadge state={r.lifecycle_state} />}
        </span>
      </div>
      <div className="text-xs text-muted-foreground truncate">{r.label}</div>
      {r.via && (
        <div className="text-xs text-muted-foreground truncate">
          {r.via.field_name} → <span className="font-mono">{r.via.target_code}</span>
          {r.via.pinned_target_revision && ` (pinned Rev ${r.via.pinned_target_revision})`}
          {r.via_count > 1 && ` +${r.via_count - 1}`}
        </div>
      )}
    </div>
  )
}

function Tile({
  label,
  value,
  hint,
  tone,
}: {
  label: string
  value: number
  hint?: string
  tone?: 'warning'
}) {
  return (
    <div className="rounded-md border bg-card px-4 py-3">
      <div className="text-xs text-muted-foreground">{label}</div>
      <div className={cn('text-2xl font-semibold', tone === 'warning' && 'text-warning')}>
        {value}
      </div>
      {hint && <div className="text-xs text-muted-foreground">{hint}</div>}
    </div>
  )
}

function groupByTable(records: ImpactRecord[]): [string, ImpactRecord[]][] {
  const groups = new Map<string, ImpactRecord[]>()
  for (const r of records) {
    const list = groups.get(r.type_name) ?? []
    list.push(r)
    groups.set(r.type_name, list)
  }
  return [...groups.entries()]
}

const csvCell = (v: string) => {
  // Text that looks like a formula is prefixed so Excel shows it as text
  const safe = /^[=+\-@]/.test(v) ? `'${v}` : v
  return /[",\n]/.test(safe) ? `"${safe.replace(/"/g, '""')}"` : safe
}

function exportCsv(impact: Impact) {
  const rows = [
    ['Links away', 'Table', 'ID', 'Revision', 'Name', 'State', 'Linked via', 'Path', 'Suspect'],
    ...[...impact.changed, ...impact.records].map((r) => [
      String(r.distance),
      r.type_name,
      r.item_code,
      r.revision,
      r.label,
      r.lifecycle_state,
      r.via ? `${r.via.field_name} → ${r.via.target_code}` : '',
      r.path.join(' > '),
      r.via?.is_suspect ? 'yes' : '',
    ]),
  ]
  const csv = '﻿' + rows.map((row) => row.map(csvCell).join(',')).join('\r\n')
  const name =
    impact.source.kind === 'change_notice' ? impact.source.number! : impact.source.record!.item_code
  downloadCsv(csv, fileName(`impact ${name}`, 'csv'))
}

/** No source yet: search for a record, or pick a recent Windchill change notice. */
function Picker() {
  const [, setSearchParams] = useSearchParams()
  const [query, setQuery] = useState('')
  const [results, setResults] = useState<SearchResult[]>([])
  const { data: notices = [] } = useQuery({
    queryKey: ['changeNotices'],
    queryFn: listChangeNotices,
  })

  useEffect(() => {
    if (query.trim().length < 2) {
      setResults([])
      return
    }
    const timer = setTimeout(() => {
      search(query.trim(), 12)
        .then(setResults)
        .catch(() => setResults([]))
    }, 200)
    return () => clearTimeout(timer)
  }, [query])

  return (
    <div className="h-full overflow-auto">
      <div className="max-w-3xl mx-auto p-8 space-y-8">
        <div>
          <h2 className="text-lg font-semibold flex items-center gap-2">
            <Radar className="h-5 w-5" />
            Impact
          </h2>
          <p className="text-sm text-muted-foreground">
            Pick what is changing to see every record, assembly, requirement and test that depends
            on it.
          </p>
        </div>

        <section className="space-y-2">
          <h3 className="text-sm font-medium">A record</h3>
          <div className="relative">
            <Search className="absolute left-2.5 top-2.5 h-4 w-4 text-muted-foreground" />
            <Input
              autoFocus
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder="Search by ID or name, e.g. BRK-1003"
              className="pl-8"
            />
          </div>
          {results.length > 0 && (
            <div className="rounded-md border divide-y">
              {results.map((r) => {
                const Icon = tableIcon(r.item_type.icon)
                return (
                  <button
                    key={r.id}
                    onClick={() => setSearchParams({ focus: r.id })}
                    className="w-full flex items-center gap-2 px-3 py-2 text-sm text-left hover:bg-muted"
                  >
                    <Icon className="h-4 w-4 text-muted-foreground" />
                    <span className="font-mono">{r.item_code}</span>
                    <span className="truncate">{r.label}</span>
                    <span className="ml-auto text-xs text-muted-foreground">
                      {r.item_type.name}
                    </span>
                  </button>
                )
              })}
            </div>
          )}
          {query.trim().length >= 2 && results.length === 0 && (
            <p className="text-sm text-muted-foreground">No records match.</p>
          )}
        </section>

        {notices.length > 0 && (
          <section className="space-y-2">
            <h3 className="text-sm font-medium flex items-center gap-2">
              A Windchill change notice <WindchillMark />
            </h3>
            <div className="rounded-md border divide-y">
              {notices.map((n) => (
                <button
                  key={n.number}
                  onClick={() => setSearchParams({ cn: n.number })}
                  className="w-full flex items-center gap-2 px-3 py-2 text-sm text-left hover:bg-muted"
                >
                  <span className="font-mono">{n.number}</span>
                  <span className="truncate">
                    {n.name ??
                      n.changed.map((c) => [c.code, c.name].filter(Boolean).join(' ')).join(', ')}
                  </span>
                  <span className="ml-auto shrink-0 text-xs text-muted-foreground">
                    changed {n.changed_count} Windchill record{n.changed_count === 1 ? '' : 's'}
                  </span>
                </button>
              ))}
            </div>
          </section>
        )}
      </div>
    </div>
  )
}
