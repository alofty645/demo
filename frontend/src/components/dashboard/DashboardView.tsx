import { useState } from 'react'
import { Link, useNavigate } from 'react-router-dom'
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
  ChartBucket,
  ChartInput,
  Dashboard,
  DashboardChartWithData,
  GroupedChartConfig,
  GroupedChartData,
  ItemTypeWithFields,
  ProgressChartData,
} from '@/api/types'
import { Button } from '@/components/ui/button'
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip'
import { cn } from '@/lib/utils'
import { BarChart, GroupedTable, LineChart, PieChart, ProgressTable } from './charts'
import { ChartDialog } from './ChartDialog'
import { LIFECYCLE_KEY, groupLabel, groupableFields } from '@/lib/dashboard'

/** Starter charts for a table with none: lifecycle, its first choice column, progress. */
function suggestedCharts(itemType: ItemTypeWithFields): ChartInput[] {
  const firstChoice = groupableFields(itemType).find((f) => f.data_type === 'enum')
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
  ]
}

export function DashboardView({ itemType }: { itemType: ItemTypeWithFields }) {
  const queryClient = useQueryClient()
  const slug = itemType.slug
  const [dialogOpen, setDialogOpen] = useState(false)
  const [editing, setEditing] = useState<DashboardChartWithData | null>(null)

  const { data, isLoading, isError, error } = useQuery({
    queryKey: ['dashboard', slug],
    queryFn: () => getDashboard(slug),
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
      <SummaryRow slug={slug} summary={data.summary} />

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
            Count records by any column, or track how many were created and released over time.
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
        <div className="grid gap-4 lg:grid-cols-2">
          {data.charts.map((chart, i) => (
            <ChartCard
              key={chart.id}
              chart={chart}
              itemType={itemType}
              isFirst={i === 0}
              isLast={i === data.charts.length - 1}
              onEdit={() => {
                setEditing(chart)
                setDialogOpen(true)
              }}
              onDelete={() => remove.mutate(chart)}
              onMove={(dir) => move.mutate({ from: i, to: i + dir })}
            />
          ))}
        </div>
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

function SummaryRow({ slug, summary }: { slug: string; summary: Dashboard['summary'] }) {
  const tiles = [
    { label: 'Records', value: summary.records.toLocaleString() },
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
}: {
  chart: DashboardChartWithData
  itemType: ItemTypeWithFields
  isFirst: boolean
  isLast: boolean
  onEdit: () => void
  onDelete: () => void
  onMove: (dir: -1 | 1) => void
}) {
  const [asTable, setAsTable] = useState(false)
  const navigate = useNavigate()
  // A bar or slice opens the Table tab showing just its records
  const openBucket = (bucket: ChartBucket) => {
    const params = new URLSearchParams({
      view: 'table',
      chart_by: (chart.config as GroupedChartConfig).group_by,
      chart_label: bucket.label,
    })
    if (bucket.key !== null) params.set('chart_key', bucket.key)
    navigate(`/t/${itemType.slug}?${params}`)
  }
  const problem = 'problem' in chart.data ? chart.data.problem : null
  const group =
    chart.kind === 'line'
      ? null
      : groupLabel(itemType, (chart.config as GroupedChartConfig).group_by)

  let subtitle = ''
  if (problem) subtitle = 'Needs fixing'
  else if (chart.kind === 'line') {
    const d = chart.data as ProgressChartData
    subtitle = d.cumulative ? 'Running total per day' : 'Per day'
  } else {
    const d = chart.data as GroupedChartData
    subtitle = `By ${group?.toLowerCase()} · ${d.records.toLocaleString()} current records`
  }

  return (
    <div
      className={cn(
        'border rounded-xl p-4 bg-card min-w-0 group/card',
        chart.kind === 'line' && 'lg:col-span-2'
      )}
    >
      <div className="flex items-start justify-between gap-2 mb-3">
        <div className="min-w-0">
          <div className="font-medium truncate">{chart.title}</div>
          <div className="text-xs text-muted-foreground">{subtitle}</div>
        </div>
        <div className="flex shrink-0 opacity-60 group-hover/card:opacity-100 focus-within:opacity-100 transition-opacity">
          <IconButton label="Show as table" onClick={() => setAsTable((v) => !v)} active={asTable}>
            <Table2 className="h-3.5 w-3.5" />
          </IconButton>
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

      {problem ? (
        <div className="flex items-center gap-2 text-sm text-warning py-6">
          <AlertTriangle className="h-4 w-4" />
          {problem}{' '}
          <button className="underline" onClick={onEdit}>
            Edit the chart
          </button>
        </div>
      ) : chart.kind === 'line' ? (
        asTable ? (
          <ProgressTable data={chart.data as ProgressChartData} />
        ) : (
          <LineChart data={chart.data as ProgressChartData} />
        )
      ) : (chart.data as GroupedChartData).buckets.length === 0 ? (
        <p className="text-sm text-muted-foreground py-6">No records yet.</p>
      ) : asTable ? (
        <GroupedTable data={chart.data as GroupedChartData} groupLabel={group ?? ''} />
      ) : chart.kind === 'pie' ? (
        <PieChart data={chart.data as GroupedChartData} onSelect={openBucket} />
      ) : (
        <BarChart data={chart.data as GroupedChartData} onSelect={openBucket} />
      )}
    </div>
  )
}
