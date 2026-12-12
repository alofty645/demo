import { useMemo, useState } from 'react'
import { Link, useNavigate, useSearchParams } from 'react-router-dom'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { toast } from 'sonner'
import {
  AlertTriangle,
  ArrowLeft,
  ArrowRight,
  Pencil,
  Plus,
  Sparkles,
  Table2,
  Trash2,
  BarChart3,
} from 'lucide-react'
import { createChart, deleteChart, getDashboard, reorderCharts } from '@/api/client'
import type {
  ChartFilter,
  ChartInput,
  ChartSelection,
  Dashboard,
  DashboardChartWithData,
  GroupedChartConfig,
  GroupedChartData,
  ItemTypeWithFields,
  KpiChartData,
  ProgressChartData,
  ScatterChartData,
} from '@/api/types'
import { Button } from '@/components/ui/button'
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip'
import { cn } from '@/lib/utils'
import {
  BarChart,
  KpiTile,
  LineChart,
  PieChart,
  PivotTable,
  ProgressTable,
  ScatterChart,
  ScatterTable,
  TrendChart,
  type BucketClick,
} from './charts'
import { ChartDialog } from './ChartDialog'
import { FilterChips } from './Filters'
import {
  LIFECYCLE_KEY,
  OTHER_KEY,
  dateFields,
  describeFilter,
  groupableFields,
  measureName,
  numericFields,
} from '@/lib/dashboard'

/** Dashboard filters live in the URL (`?filters=`), so a filtered view can be shared as a link. */
function useDashboardFilters() {
  const [searchParams, setSearchParams] = useSearchParams()
  const raw = searchParams.get('filters')
  const filters = useMemo<ChartFilter[]>(() => {
    try {
      const parsed = raw ? JSON.parse(raw) : []
      return Array.isArray(parsed) ? parsed : []
    } catch {
      return []
    }
  }, [raw])
  const setFilters = (next: ChartFilter[]) =>
    setSearchParams(
      (prev) => {
        const p = new URLSearchParams(prev)
        if (next.length) p.set('filters', JSON.stringify(next))
        else p.delete('filters')
        return p
      },
      { replace: true }
    )
  return [filters, setFilters] as const
}

/** Starter charts for a table with none: progress, lifecycle, its first choice column, a date trend, a total. */
function suggestedCharts(itemType: ItemTypeWithFields): ChartInput[] {
  const firstChoice = groupableFields(itemType).find((f) => f.data_type === 'enum')
  const firstDate = dateFields(itemType)[0]
  const firstNumber = numericFields(itemType)[0]
  return [
    {
      title: `${itemType.name} progress over time`,
      kind: 'line',
      config: { series: ['created', 'submitted', 'released'], cumulative: true },
    },
    {
      title: `${itemType.name} by lifecycle state`,
      kind: 'pie',
      config: { group_by: LIFECYCLE_KEY, measure: 'count' },
    },
    ...(firstChoice
      ? [
          {
            title: `${itemType.name} by ${firstChoice.name.toLowerCase()}`,
            kind: 'bar' as const,
            config: { group_by: firstChoice.key, measure: 'count' as const },
          },
        ]
      : []),
    ...(firstDate
      ? [
          {
            title: `${itemType.name} by ${firstDate.name.toLowerCase()}`,
            kind: 'trend' as const,
            config: { group_by: firstDate.key, step: 'month' as const, cumulative: false },
          },
        ]
      : []),
    ...(firstNumber
      ? [
          {
            title: `Total ${firstNumber.name.toLowerCase()}`,
            kind: 'kpi' as const,
            config: { measure: 'sum' as const, value_field: firstNumber.key },
          },
        ]
      : []),
  ]
}

export function DashboardView({ itemType }: { itemType: ItemTypeWithFields }) {
  const queryClient = useQueryClient()
  const slug = itemType.slug
  const [dialogOpen, setDialogOpen] = useState(false)
  const [editing, setEditing] = useState<DashboardChartWithData | null>(null)

  const [filters, setFilters] = useDashboardFilters()
  const { data, isLoading, isError, error } = useQuery({
    queryKey: ['dashboard', slug, filters],
    queryFn: () => getDashboard(slug, filters),
    placeholderData: (prev) => prev,
  })

  const refresh = () => queryClient.invalidateQueries({ queryKey: ['dashboard', slug] })

  const addSuggested = useMutation({
    mutationFn: async () => {
      for (const chart of suggestedCharts(itemType)) await createChart(slug, chart)
    },
    onSuccess: () => {
      refresh()
      toast.success('Added suggested charts')
    },
    onError: (e: Error) => toast.error(e.message),
  })

  const remove = useMutation({
    mutationFn: (chart: DashboardChartWithData) => deleteChart(slug, chart.id),
    onSuccess: (_, chart) => {
      refresh()
      toast.success(`Removed "${chart.title}"`, {
        action: {
          label: 'Undo',
          onClick: () =>
            createChart(slug, { title: chart.title, kind: chart.kind, config: chart.config })
              .then(refresh)
              .catch((e: Error) => toast.error(e.message)),
        },
      })
    },
    onError: (e: Error) => toast.error(e.message),
  })

  const move = useMutation({
    mutationFn: ({ from, to }: { from: number; to: number }) => {
      const ids = (data?.charts ?? []).map((c) => c.id)
      const [id] = ids.splice(from, 1)
      ids.splice(to, 0, id)
      return reorderCharts(slug, ids)
    },
    onSuccess: refresh,
    onError: (e: Error) => {
      refresh()
      toast.error(e.message)
    },
  })

  const card = (chart: DashboardChartWithData, i: number) => (
    <ChartCard
      key={chart.id}
      chart={chart}
      itemType={itemType}
      isFirst={i === 0}
      isLast={i === (data?.charts.length ?? 0) - 1}
      onEdit={() => {
        setEditing(chart)
        setDialogOpen(true)
      }}
      onDelete={() => remove.mutate(chart)}
      onMove={(dir) => move.mutate({ from: i, to: i + dir })}
      dashboardFilters={filters}
      onFilter={(add) => setFilters([...filters, ...add])}
    />
  )

  const openNew = () => {
    setEditing(null)
    setDialogOpen(true)
  }

  if (isLoading) {
    return <div className="p-6 animate-pulse text-muted-foreground">Counting records…</div>
  }
  if (isError || !data) {
    return (
      <div className="p-6 text-destructive">
        Couldn't load the dashboard: {(error as Error)?.message}
      </div>
    )
  }

  return (
    <div className="p-4 space-y-4">
      <FilterChips
        itemType={itemType}
        filters={filters}
        onChange={setFilters}
        addLabel={filters.length ? 'Add filter' : 'Filter dashboard'}
      />
      <SummaryRow slug={slug} summary={data.summary} filtered={filters.length > 0} />

      <div className="flex items-center justify-between">
        <h3 className="text-sm font-medium text-muted-foreground">Charts</h3>
        <Button size="sm" variant="outline" onClick={openNew}>
          <Plus className="h-4 w-4 mr-1" />
          Add chart
        </Button>
      </div>

      {data.charts.length === 0 ? (
        <div className="border border-dashed rounded-xl p-10 text-center space-y-3">
          <BarChart3 className="h-8 w-8 mx-auto text-muted-foreground" />
          <div className="font-medium">No charts yet</div>
          <p className="text-sm text-muted-foreground max-w-md mx-auto">
            Count, add up or average records by any column, follow dates over time, or compare two
            numbers.
          </p>
          <div className="flex justify-center gap-2">
            <Button
              size="sm"
              onClick={() => addSuggested.mutate()}
              disabled={addSuggested.isPending}
            >
              <Sparkles className="h-4 w-4 mr-1" />
              Add suggested charts
            </Button>
            <Button size="sm" variant="outline" onClick={openNew}>
              <Plus className="h-4 w-4 mr-1" />
              Build your own
            </Button>
          </div>
        </div>
      ) : (
        <>
          {data.charts.some((c) => c.kind === 'kpi') && (
            <div className="grid gap-4 grid-cols-2 lg:grid-cols-4">
              {data.charts.map((chart, i) => chart.kind === 'kpi' && card(chart, i))}
            </div>
          )}
          <div className="grid gap-4 lg:grid-cols-2">
            {data.charts.map((chart, i) => chart.kind !== 'kpi' && card(chart, i))}
          </div>
        </>
      )}

      <ChartDialog
        open={dialogOpen}
        onOpenChange={setDialogOpen}
        itemType={itemType}
        chart={editing}
      />
    </div>
  )
}

function SummaryRow({
  slug,
  summary,
  filtered,
}: {
  slug: string
  summary: Dashboard['summary']
  filtered: boolean
}) {
  const tiles = [
    { label: filtered ? 'Records (filtered)' : 'Records', value: summary.records.toLocaleString() },
    { label: 'Draft', value: summary.draft.toLocaleString() },
    { label: 'In review', value: summary.in_review.toLocaleString() },
    { label: 'Released', value: summary.released.toLocaleString() },
  ]
  const clean = summary.clean_pct
  return (
    <div className="grid grid-cols-2 md:grid-cols-5 gap-3">
      {tiles.map((t) => (
        <div key={t.label} className="border rounded-xl px-4 py-3 bg-card">
          <div className="text-xs text-muted-foreground">{t.label}</div>
          <div className="text-2xl font-semibold tabular-nums">{t.value}</div>
        </div>
      ))}
      <Link
        to={clean < 100 ? `/t/${slug}?issue=any` : '/quality'}
        className="border rounded-xl px-4 py-3 bg-card hover:bg-accent transition-colors"
      >
        <div className="text-xs text-muted-foreground">Clean records</div>
        <div className="text-2xl font-semibold tabular-nums flex items-center gap-2">
          {Number.isInteger(clean) ? clean : clean.toFixed(1)}%
          {clean < 95 && (
            <span className="flex items-center gap-1 text-xs font-normal text-warning">
              <AlertTriangle className="h-3.5 w-3.5" />
              Check
            </span>
          )}
        </div>
      </Link>
    </div>
  )
}

function IconButton({
  label,
  onClick,
  disabled,
  active,
  children,
}: {
  label: string
  onClick: () => void
  disabled?: boolean
  active?: boolean
  children: React.ReactNode
}) {
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <Button
          variant="ghost"
          size="icon"
          className={cn('h-7 w-7', active && 'bg-accent')}
          aria-label={label}
          aria-pressed={active}
          onClick={onClick}
          disabled={disabled}
        >
          {children}
        </Button>
      </TooltipTrigger>
      <TooltipContent>{label}</TooltipContent>
    </Tooltip>
  )
}

function ChartCard({
  chart,
  itemType,
  isFirst,
  isLast,
  onEdit,
  onDelete,
  onMove,
  dashboardFilters,
  onFilter,
}: {
  chart: DashboardChartWithData
  itemType: ItemTypeWithFields
  isFirst: boolean
  isLast: boolean
  onEdit: () => void
  onDelete: () => void
  onMove: (dir: -1 | 1) => void
  dashboardFilters: ChartFilter[]
  onFilter: (filters: ChartFilter[]) => void
}) {
  const [asTable, setAsTable] = useState(false)
  const [menu, setMenu] = useState<BucketClick | null>(null)
  const navigate = useNavigate()
  const problem = 'problem' in chart.data ? chart.data.problem : null
  const grouped = ['bar', 'pie', 'table', 'trend'].includes(chart.kind)
  const config = chart.config as GroupedChartConfig
  const chartFilters = (chart.config as { filters?: ChartFilter[] }).filters ?? []

  // What one bar, slice, part or cell stands for: its records, and filters for it
  const selectionOf = (click: BucketClick) => {
    const data = chart.data as GroupedChartData
    const part = click.part !== null ? data.series?.[click.part] : undefined
    const sel: ChartSelection = {
      group_by: config.group_by,
      step: config.step,
      key: click.bucket.key,
      ...(part
        ? { split_by: config.split_by, split_step: config.split_step, split_key: part.key }
        : {}),
      filters: [...chartFilters, ...dashboardFilters],
    }
    const add: ChartFilter[] = [
      {
        column: config.group_by,
        ...(config.step ? { step: config.step } : {}),
        values: [click.bucket.key],
      },
      ...(part && config.split_by && part.key !== OTHER_KEY
        ? [
            {
              column: config.split_by,
              ...(config.split_step ? { step: config.split_step } : {}),
              values: [part.key],
            },
          ]
        : []),
    ]
    const label = part ? `${click.bucket.label} · ${part.label}` : click.bucket.label
    const count = part ? (click.bucket.parts?.[click.part!]?.count ?? 0) : click.bucket.count
    return { sel, add, label, count }
  }

  const openRecords = (sel: ChartSelection, label: string) => {
    const params = new URLSearchParams({
      view: 'table',
      chart_sel: JSON.stringify(sel),
      chart_label: label,
    })
    navigate(`/t/${itemType.slug}?${params}`)
  }

  let subtitle = ''
  if (problem) subtitle = 'Needs fixing'
  else if (chart.kind === 'line') {
    const d = chart.data as ProgressChartData
    subtitle = d.cumulative ? 'Running total per day' : 'Per day'
  } else if (chart.kind === 'scatter') {
    const d = chart.data as ScatterChartData
    subtitle = `${d.y.name} against ${d.x.name}${d.color ? `, coloured by ${d.color.toLowerCase()}` : ''}`
  } else if (chart.kind === 'kpi') {
    subtitle = ''
  } else {
    const d = chart.data as GroupedChartData
    const by = d.group.step
      ? `${d.group.name.toLowerCase()} (by ${d.group.step})`
      : d.group.name.toLowerCase()
    const split = d.split ? ` and ${d.split.name.toLowerCase()}` : ''
    subtitle = `${measureName(d.measure, d.value_field)} by ${by}${split} · ${d.records.toLocaleString()} records`
  }
  if (chartFilters.length && !problem) {
    subtitle += `${subtitle ? ' · ' : ''}only ${chartFilters.map((f) => describeFilter(itemType, f)).join('; ')}`
  }

  const onSelect = (click: BucketClick) => setMenu(click)
  const wide = chart.kind === 'line' || chart.kind === 'trend' || chart.kind === 'table'

  let body: React.ReactNode
  if (problem) {
    body = (
      <div className="flex items-center gap-2 text-sm text-warning py-6">
        <AlertTriangle className="h-4 w-4" />
        {problem}{' '}
        <button className="underline" onClick={onEdit}>
          Edit the chart
        </button>
      </div>
    )
  } else if (chart.kind === 'line') {
    const d = chart.data as ProgressChartData
    body = asTable ? <ProgressTable data={d} /> : <LineChart data={d} />
  } else if (chart.kind === 'kpi') {
    body = <KpiTile data={chart.data as KpiChartData} />
  } else if (chart.kind === 'scatter') {
    const d = chart.data as ScatterChartData
    body =
      d.points.length === 0 ? (
        <p className="text-sm text-muted-foreground py-6">
          No records have both {d.x.name.toLowerCase()} and {d.y.name.toLowerCase()} yet.
        </p>
      ) : asTable ? (
        <ScatterTable data={d} />
      ) : (
        <ScatterChart
          data={d}
          onSelect={(p) => navigate(`/t/${itemType.slug}?view=table&item=${p.id}`)}
        />
      )
  } else {
    const d = chart.data as GroupedChartData
    body =
      d.buckets.length === 0 ? (
        <p className="text-sm text-muted-foreground py-6">No records match.</p>
      ) : asTable || chart.kind === 'table' ? (
        <PivotTable data={d} heat={chart.kind === 'table'} onSelect={onSelect} />
      ) : chart.kind === 'pie' ? (
        <PieChart data={d} onSelect={onSelect} />
      ) : chart.kind === 'trend' ? (
        <TrendChart data={d} cumulative={!!config.cumulative} onSelect={onSelect} />
      ) : (
        <BarChart data={d} onSelect={onSelect} />
      )
  }

  const picked = menu && grouped ? selectionOf(menu) : null

  return (
    <div
      className={cn(
        'border rounded-xl p-4 bg-card min-w-0 group/card relative',
        wide && 'lg:col-span-2'
      )}
    >
      <div className={cn('flex items-start justify-between gap-2', chart.kind !== 'kpi' && 'mb-3')}>
        <div className="min-w-0">
          <div className={cn('font-medium', chart.kind === 'kpi' ? 'text-sm' : 'truncate')}>
            {chart.title}
          </div>
          {subtitle && (
            <div className="text-xs text-muted-foreground truncate" title={subtitle}>
              {subtitle}
            </div>
          )}
        </div>
        <div
          className={cn(
            'flex shrink-0 transition-opacity group-hover/card:opacity-100 focus-within:opacity-100',
            chart.kind === 'kpi'
              ? 'absolute right-2 top-2 opacity-0 bg-card rounded-md'
              : 'opacity-60'
          )}
        >
          {chart.kind !== 'kpi' && chart.kind !== 'table' && (
            <IconButton
              label="Show as table"
              onClick={() => setAsTable((v) => !v)}
              active={asTable}
            >
              <Table2 className="h-3.5 w-3.5" />
            </IconButton>
          )}
          <IconButton label="Move earlier" onClick={() => onMove(-1)} disabled={isFirst}>
            <ArrowLeft className="h-3.5 w-3.5" />
          </IconButton>
          <IconButton label="Move later" onClick={() => onMove(1)} disabled={isLast}>
            <ArrowRight className="h-3.5 w-3.5" />
          </IconButton>
          <IconButton label="Edit chart" onClick={onEdit}>
            <Pencil className="h-3.5 w-3.5" />
          </IconButton>
          <IconButton label="Remove chart" onClick={onDelete}>
            <Trash2 className="h-3.5 w-3.5" />
          </IconButton>
        </div>
      </div>

      <div className="relative" data-chart-box>
        {body}
        {picked && menu && (
          <>
            <div className="fixed inset-0 z-20" onClick={() => setMenu(null)} />
            <div
              role="menu"
              className="absolute z-30 min-w-52 rounded-md border bg-popover p-1 shadow-lg text-sm"
              style={{ left: Math.max(0, menu.x - 8), top: menu.y + 8 }}
              onKeyDown={(e) => e.key === 'Escape' && setMenu(null)}
            >
              <div className="px-2 py-1 text-xs text-muted-foreground truncate max-w-64">
                {picked.label}
              </div>
              <button
                role="menuitem"
                autoFocus
                className="w-full text-left px-2 py-1.5 rounded hover:bg-accent focus:bg-accent outline-none"
                onClick={() => {
                  setMenu(null)
                  onFilter(picked.add)
                }}
              >
                Filter dashboard to this
              </button>
              <button
                role="menuitem"
                className="w-full text-left px-2 py-1.5 rounded hover:bg-accent focus:bg-accent outline-none"
                onClick={() => {
                  setMenu(null)
                  openRecords(picked.sel, picked.label)
                }}
              >
                Open {picked.count.toLocaleString()} {picked.count === 1 ? 'record' : 'records'}
              </button>
            </div>
          </>
        )}
      </div>
    </div>
  )
}
