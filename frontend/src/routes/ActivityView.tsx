import { useEffect, useMemo, useRef, useState } from 'react'
import { useInfiniteQuery, useQuery } from '@tanstack/react-query'
import { useNavigate, useSearchParams } from 'react-router-dom'
import { toast } from 'sonner'
import { Download, History, Search, X } from 'lucide-react'
import { downloadActivityCsv, listActivity, listItemTypes, listUsers } from '@/api/client'
import type { ActivityEntry, ActivityFilters } from '@/api/types'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { ScrollArea } from '@/components/ui/scroll-area'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip'
import { DesignAuditLog } from '@/components/design/DesignAuditLog'
import {
  ACTION_LABELS,
  actionLabel,
  actionVariant,
  changeValues,
  formatValue,
  localDayStart,
  shownFieldKey,
  type FieldLabeler,
} from '@/lib/activity'
import { relativeTime } from '@/lib/editConflict'
import { cn, formatDate } from '@/lib/utils'

const ALL = '__all__'
const FILTER_KEYS = ['type', 'item_code', 'user_id', 'action', 'from', 'to', 'q', 'batch'] as const

/** Central, filterable log of every change across all tables. Filters live in the URL. */
export function ActivityView() {
  const navigate = useNavigate()
  const [params, setParams] = useSearchParams()
  const [searchText, setSearchText] = useState(params.get('q') ?? '')
  // Record changes (audit log) or design changes (tables and dashboards)
  const designLog = params.get('log') === 'design'
  const setLog = (design: boolean) =>
    setParams(
      (prev) => {
        const next = new URLSearchParams(prev)
        if (design) next.set('log', 'design')
        else next.delete('log')
        return next
      },
      { replace: true }
    )

  const setParam = (key: (typeof FILTER_KEYS)[number], value: string | null) => {
    setParams(
      (prev) => {
        const next = new URLSearchParams(prev)
        if (value) next.set(key, value)
        else next.delete(key)
        return next
      },
      { replace: true }
    )
  }

  // Debounce the free-text box into the URL
  useEffect(() => {
    const current = params.get('q') ?? ''
    if (searchText === current) return
    const timer = setTimeout(() => setParam('q', searchText.trim() || null), 300)
    return () => clearTimeout(timer)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [searchText])

  const selectedActions = useMemo(
    () => (params.get('action') ?? '').split(',').filter(Boolean),
    [params]
  )
  const fromDate = params.get('from') ?? ''
  const toDate = params.get('to') ?? ''

  // The API takes instants; the person picks calendar days in their own time zone.
  const filters: ActivityFilters = useMemo(
    () => ({
      type: params.get('type') ?? undefined,
      item_code: params.get('item_code') ?? undefined,
      user_id: params.get('user_id') ?? undefined,
      action: selectedActions,
      from: fromDate ? localDayStart(fromDate) : undefined,
      to: toDate ? localDayStart(toDate, 1) : undefined,
      q: params.get('q') ?? undefined,
      batch: params.get('batch') ?? undefined,
    }),
    [params, selectedActions, fromDate, toDate]
  )

  const { data: itemTypes = [] } = useQuery({ queryKey: ['itemTypes'], queryFn: listItemTypes })
  const { data: users = [] } = useQuery({ queryKey: ['users'], queryFn: listUsers })
  // "parts.weight_kg" → "Weight kg", so changes read with the column names people see
  const fieldNames = useMemo(
    () =>
      new Map(
        itemTypes.flatMap((t) => t.fields.map((f) => [`${t.slug}.${f.key}`, f.name] as const))
      ),
    [itemTypes]
  )

  const { data, fetchNextPage, hasNextPage, isFetchingNextPage, isLoading, isError, error } =
    useInfiniteQuery({
      queryKey: ['activity', filters],
      queryFn: ({ pageParam }) => listActivity(filters, pageParam),
      initialPageParam: null as string | null,
      getNextPageParam: (last) => last.next_cursor,
    })
  const entries = data?.pages.flatMap((p) => p.entries) ?? []

  // Infinite scroll: load the next page when the sentinel comes into view
  const sentinel = useRef<HTMLDivElement>(null)
  useEffect(() => {
    const el = sentinel.current
    if (!el) return
    const observer = new IntersectionObserver((obs) => {
      if (obs[0].isIntersecting && hasNextPage && !isFetchingNextPage) fetchNextPage()
    })
    observer.observe(el)
    return () => observer.disconnect()
  }, [hasNextPage, isFetchingNextPage, fetchNextPage])

  const toggleAction = (action: string) => {
    const next = selectedActions.includes(action)
      ? selectedActions.filter((a) => a !== action)
      : [...selectedActions, action]
    setParam('action', next.join(',') || null)
  }

  const hasFilters = FILTER_KEYS.some((k) => params.get(k))
  const clearAll = () => {
    setSearchText('')
    setParams(new URLSearchParams(), { replace: true })
  }

  const [exporting, setExporting] = useState(false)
  const exportCsv = async () => {
    setExporting(true)
    try {
      await downloadActivityCsv(filters)
    } catch (e) {
      toast.error("Couldn't export", { description: (e as Error).message })
    } finally {
      setExporting(false)
    }
  }

  return (
    <div className="h-full flex flex-col">
      <div className="p-4 border-b space-y-3">
        <div className="flex items-center gap-3">
          <History className="h-5 w-5" />
          <h2 className="text-xl font-semibold">Activity</h2>
          <span className="text-sm text-muted-foreground">Every change, across every table</span>
          <div className="flex rounded-md border p-0.5 text-xs" role="group" aria-label="Log">
            {[
              { design: false, label: 'Record changes' },
              { design: true, label: 'Design changes' },
            ].map((o) => (
              <button
                key={o.label}
                type="button"
                aria-pressed={designLog === o.design}
                onClick={() => setLog(o.design)}
                className={cn(
                  'rounded px-2.5 py-1 transition-colors',
                  designLog === o.design ? 'bg-primary text-primary-foreground' : 'hover:bg-accent'
                )}
              >
                {o.label}
              </button>
            ))}
          </div>
          <Button
            variant="outline"
            size="sm"
            className={cn('ml-auto', designLog && 'hidden')}
            onClick={exportCsv}
            disabled={exporting}
          >
            <Download className="h-4 w-4 mr-1" />
            {exporting ? 'Exporting...' : 'Export CSV'}
          </Button>
        </div>

        <div className="flex flex-wrap items-end gap-3">
          <div className={cn('space-y-1', designLog && 'hidden')}>
            <Label className="text-xs text-muted-foreground">Search</Label>
            <div className="relative">
              <Search className="absolute left-2 top-2.5 h-4 w-4 text-muted-foreground" />
              <Input
                className="pl-8 w-56 h-9"
                placeholder="Values, comments, records…"
                value={searchText}
                onChange={(e) => setSearchText(e.target.value)}
              />
            </div>
          </div>
          <div className="space-y-1">
            <Label className="text-xs text-muted-foreground">Table</Label>
            <Select
              value={params.get('type') ?? ALL}
              onValueChange={(v) => setParam('type', v === ALL ? null : v)}
            >
              <SelectTrigger className="w-44 h-9" aria-label="Table">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value={ALL}>All tables</SelectItem>
                {itemTypes.map((t) => (
                  <SelectItem key={t.slug} value={t.slug}>
                    {t.name}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>
          <div className={cn('space-y-1', designLog && 'hidden')}>
            <Label className="text-xs text-muted-foreground">User</Label>
            <Select
              value={params.get('user_id') ?? ALL}
              onValueChange={(v) => setParam('user_id', v === ALL ? null : v)}
            >
              <SelectTrigger className="w-44 h-9" aria-label="User">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value={ALL}>Everyone</SelectItem>
                {users.map((u) => (
                  <SelectItem key={u.id} value={u.id}>
                    {u.name}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>
          <div className={cn('space-y-1', designLog && 'hidden')}>
            <Label className="text-xs text-muted-foreground">From</Label>
            <Input
              type="date"
              className="h-9 w-40"
              value={fromDate}
              max={toDate || undefined}
              onChange={(e) => setParam('from', e.target.value || null)}
            />
          </div>
          <div className={cn('space-y-1', designLog && 'hidden')}>
            <Label className="text-xs text-muted-foreground">To</Label>
            <Input
              type="date"
              className="h-9 w-40"
              value={toDate}
              min={fromDate || undefined}
              onChange={(e) => setParam('to', e.target.value || null)}
            />
          </div>
          {params.get('item_code') && (
            <Badge variant="secondary" className="h-9 gap-1 px-3 text-sm">
              Record <span className="font-mono">{params.get('item_code')}</span>
              <button aria-label="Clear record filter" onClick={() => setParam('item_code', null)}>
                <X className="h-3 w-3" />
              </button>
            </Badge>
          )}
          {params.get('batch') && (
            <Badge variant="secondary" className="h-9 gap-1 px-3 text-sm">
              One spreadsheet import
              <button aria-label="Clear import filter" onClick={() => setParam('batch', null)}>
                <X className="h-3 w-3" />
              </button>
            </Badge>
          )}
          {hasFilters && (
            <Button variant="ghost" size="sm" className="h-9" onClick={clearAll}>
              Clear filters
            </Button>
          )}
        </div>

        <div
          className={cn('flex flex-wrap gap-1.5', designLog && 'hidden')}
          role="group"
          aria-label="Actions"
        >
          {Object.keys(ACTION_LABELS).map((action) => {
            const on = selectedActions.includes(action)
            return (
              <button
                key={action}
                onClick={() => toggleAction(action)}
                aria-pressed={on}
                className={cn(
                  'rounded-full border px-2.5 py-0.5 text-xs transition-colors',
                  on ? 'bg-primary text-primary-foreground border-primary' : 'hover:bg-accent'
                )}
              >
                {actionLabel(action)}
              </button>
            )
          })}
        </div>
      </div>

      {designLog && <DesignAuditLog typeSlug={params.get('type')} />}
      <ScrollArea className={cn('flex-1', designLog && 'hidden')}>
        <table className="w-full text-sm">
          <thead className="sticky top-0 bg-card border-b text-left text-xs text-muted-foreground">
            <tr>
              <th className="px-4 py-2 font-medium w-36">Time</th>
              <th className="px-4 py-2 font-medium w-36">User</th>
              <th className="px-4 py-2 font-medium w-32">Action</th>
              <th className="px-4 py-2 font-medium w-56">Record</th>
              <th className="px-4 py-2 font-medium">Change</th>
            </tr>
          </thead>
          <tbody>
            {entries.map((e) => (
              <ActivityRow
                key={e.id}
                entry={e}
                fieldLabel={(key) => fieldNames.get(`${e.type_slug}.${key}`) ?? key}
                onOpen={() => navigate(`/t/${e.type_slug}?item=${e.item_id}`)}
              />
            ))}
          </tbody>
        </table>
        {isLoading && <p className="p-6 text-center text-muted-foreground">Loading…</p>}
        {isError && <p className="p-6 text-center text-destructive">{(error as Error).message}</p>}
        {!isLoading && !isError && entries.length === 0 && (
          <p className="p-6 text-center text-muted-foreground">
            {hasFilters ? 'No activity matches these filters.' : 'No activity yet.'}
          </p>
        )}
        <div ref={sentinel} className="h-8" />
        {isFetchingNextPage && (
          <p className="pb-6 text-center text-muted-foreground">Loading more…</p>
        )}
        {!hasNextPage && entries.length > 0 && (
          <p className="pb-6 text-center text-xs text-muted-foreground">
            {entries.length} {entries.length === 1 ? 'entry' : 'entries'}
          </p>
        )}
      </ScrollArea>
    </div>
  )
}

function ActivityRow({
  entry: e,
  fieldLabel,
  onOpen,
}: {
  entry: ActivityEntry
  fieldLabel: FieldLabeler
  onOpen: () => void
}) {
  return (
    <tr
      className="border-b hover:bg-accent/50 cursor-pointer align-top"
      onClick={onOpen}
      title={`Open ${e.item_code} Rev ${e.revision}`}
    >
      <td className="px-4 py-2 whitespace-nowrap">
        <Tooltip>
          <TooltipTrigger asChild>
            <span>{relativeTime(e.changed_at)}</span>
          </TooltipTrigger>
          <TooltipContent>{formatDate(e.changed_at)}</TooltipContent>
        </Tooltip>
      </td>
      <td className="px-4 py-2 whitespace-nowrap">{e.user_name}</td>
      <td className="px-4 py-2">
        <Badge variant={actionVariant(e.action)} className="text-xs whitespace-nowrap">
          {actionLabel(e.action)}
        </Badge>
      </td>
      <td className="px-4 py-2">
        <div className="flex items-center gap-1.5">
          <span className="font-mono">{e.item_code}</span>
          <Badge variant="outline" className="text-xs">
            Rev {e.revision}
          </Badge>
        </div>
        <div className="text-xs text-muted-foreground">{e.type_name}</div>
      </td>
      <td className="px-4 py-2">
        <ChangeSummary entry={e} fieldLabel={fieldLabel} />
      </td>
    </tr>
  )
}

function ChangeSummary({
  entry: e,
  fieldLabel,
}: {
  entry: ActivityEntry
  fieldLabel: FieldLabeler
}) {
  const comment = e.comment ? <div className="text-xs italic mt-0.5">“{e.comment}”</div> : null
  // New records (created or imported) list their values; there is nothing to strike through
  if (e.action === 'CREATE' || (e.action === 'IMPORT' && e.old_value === null)) {
    return (
      <div className="text-muted-foreground truncate max-w-xl">
        {formatValue(e.new_value, fieldLabel)}
        {comment}
      </div>
    )
  }
  const fieldKey = shownFieldKey(e.field_key)
  const change = changeValues(e)
  return (
    <div>
      {fieldKey && <span className="font-medium mr-2">{fieldLabel(fieldKey)}</span>}
      {(change.old !== null || change.new !== null) && (
        <span>
          <span className="text-muted-foreground line-through decoration-muted-foreground/50">
            {formatValue(change.old, fieldLabel)}
          </span>
          {' → '}
          <span>{formatValue(change.new, fieldLabel)}</span>
        </span>
      )}
      {comment}
    </div>
  )
}
