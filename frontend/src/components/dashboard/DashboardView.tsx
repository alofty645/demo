import { useRef, useState } from 'react'
import { Link, useNavigate } from 'react-router-dom'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { toast } from 'sonner'
import {
  AlertTriangle,
  ArrowLeft,
  ArrowRight,
  ChevronRight,
  Download,
  History,
  MessageSquareText,
  LayoutDashboard,
  Pencil,
  Plus,
  Sparkles,
  Table2,
  Trash2,
  BarChart3,
} from 'lucide-react'
import {
  createChart,
  deleteChart,
  getDashboard,
  openTableDashboardDraft,
  previewChart,
  reorderCharts,
  updateChart,
} from '@/api/client'
import { DraftBar } from '@/components/design/DraftBar'
import { useDraftParam } from '@/lib/draftParam'
import type {
  ChartData,
  ChartFilter,
  ChartKind,
  ChartInput,
  ChartSelection,
  Dashboard,
  DashboardChartWithData,
  GroupedChartConfig,
  GroupedChartData,
  ItemTypeWithFields,
  ProgressChartData,
  ScatterChartData,
} from '@/api/types'
import { Button } from '@/components/ui/button'
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip'
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover'
import { chartCsv, downloadChartPng, downloadCsv, fileName } from '@/lib/chartExport'
import { cn } from '@/lib/utils'
import { type BucketClick } from './charts'
import { ChartDialog } from './ChartDialog'
import { CopyToDashboardDialog } from './SharedDashboardDialogs'
import { FilterChips } from './Filters'
import { useDashboardFilters } from '@/lib/dashboardFilters'
import { ChartBody } from './ChartBody'
import { RAG_STYLES } from '@/lib/notes'
import { NoteDialog, NoteHistoryDialog } from './NoteDialog'
import { useChartColumns } from '@/lib/chartColumns'
import {
  LIFECYCLE_KEY,
  OTHER_KEY,
  dateFields,
  describeFilter,
  groupableFields,
  measureName,
  numericFields,
} from '@/lib/dashboard'

const NO_FILTERS: ChartFilter[] = []

/** One drill-down step: the chart narrowed to `label` and grouped by another column. */
interface DrillStep {
  label: string
  kind: ChartKind
  config: GroupedChartConfig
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
  const [noteOpen, setNoteOpen] = useState(false)
  const [copying, setCopying] = useState<ChartInput | null>(null)

  const [filters, setFilters] = useDashboardFilters()
  const [draft, setDraft] = useDraftParam()
  const { data, isLoading, isError, error } = useQuery({
    queryKey: ['dashboard', slug, filters, draft],
    queryFn: () => getDashboard(slug, filters, draft),
    placeholderData: (prev) => prev,
  })

  const refresh = () => queryClient.invalidateQueries({ queryKey: ['dashboard', slug] })
  // Changes go to the person's own draft; the live view is read only
  const editable = !!data?.draft && data.draft.state === 'draft'
  const openDraft = useMutation({
    mutationFn: () => openTableDashboardDraft(slug),
    onSuccess: (d) => setDraft(d.id),
    onError: (e: Error) => toast.error(e.message),
  })

  const addSuggested = useMutation({
    mutationFn: async () => {
      for (const chart of suggestedCharts(itemType)) await createChart(slug, chart, draft)
    },
    onSuccess: () => {
      refresh()
      toast.success('Added suggested charts')
    },
    onError: (e: Error) => toast.error(e.message),
  })

  const remove = useMutation({
    mutationFn: (chart: DashboardChartWithData) => deleteChart(slug, chart.id, draft),
    onSuccess: (_, chart) => {
      refresh()
      toast.success(`Removed "${chart.title}"`, {
        action: {
          label: 'Undo',
          onClick: () =>
            createChart(slug, { title: chart.title, kind: chart.kind, config: chart.config }, draft)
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
      return reorderCharts(slug, ids, draft)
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
      editable={editable}
      onEdit={() => {
        setEditing(chart)
        if (chart.kind === 'note') setNoteOpen(true)
        else setDialogOpen(true)
      }}
      onDelete={() => remove.mutate(chart)}
      onMove={(dir) => move.mutate({ from: i, to: i + dir })}
      dashboardFilters={filters}
      onFilter={(add) => setFilters([...filters, ...add])}
      onCopy={
        chart.kind === 'note'
          ? undefined
          : () => setCopying({ title: chart.title, kind: chart.kind, config: chart.config })
      }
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

  const saveTo = (input: ChartInput) =>
    editing ? updateChart(slug, editing.id, input, draft) : createChart(slug, input, draft)

  return (
    <div className="p-4 space-y-4">
      <DraftBar
        what="dashboard"
        draft={data.draft}
        openDraft={data.open_draft}
        onEdit={() => openDraft.mutate()}
        editing={openDraft.isPending}
        onLeave={() => setDraft(null)}
        invalidate={refresh}
      />
      <FilterChips
        itemType={itemType}
        filters={filters}
        onChange={setFilters}
        addLabel={filters.length ? 'Add filter' : 'Filter dashboard'}
      />
      <SummaryRow slug={slug} summary={data.summary} filtered={filters.length > 0} />

      <div className="flex items-center justify-between">
        <h3 className="text-sm font-medium text-muted-foreground">Charts</h3>
        <div className={cn('flex gap-2', !editable && 'hidden')}>
          <Button
            size="sm"
            variant="outline"
            onClick={() => {
              setEditing(null)
              setNoteOpen(true)
            }}
          >
            <MessageSquareText className="h-4 w-4 mr-1" />
            Add commentary
          </Button>
          <Button size="sm" variant="outline" onClick={openNew}>
            <Plus className="h-4 w-4 mr-1" />
            Add chart
          </Button>
        </div>
      </div>

      {data.charts.length === 0 ? (
        <div className="border border-dashed rounded-xl p-10 text-center space-y-3">
          <BarChart3 className="h-8 w-8 mx-auto text-muted-foreground" />
          <div className="font-medium">No charts yet</div>
          <p className="text-sm text-muted-foreground max-w-md mx-auto">
            Count, add up or average records by any column, follow dates over time, or compare two
            numbers.
          </p>
          <div className={cn('flex justify-center gap-2', !editable && 'hidden')}>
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
        saveTo={saveTo}
      />
      <NoteDialog
        open={noteOpen}
        onOpenChange={setNoteOpen}
        hostSlug={slug}
        defaultTable={slug}
        chart={editing}
        saveTo={saveTo}
      />
      <CopyToDashboardDialog
        open={!!copying}
        onOpenChange={(o) => !o && setCopying(null)}
        table={slug}
        chart={copying}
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

export function ChartCard({
  chart,
  itemType,
  isFirst,
  isLast,
  onEdit,
  onDelete,
  onMove,
  dashboardFilters = NO_FILTERS,
  onFilter,
  tableName,
  onCopy,
  note,
  readOnly = false,
  editable = true,
}: {
  chart: DashboardChartWithData
  itemType: ItemTypeWithFields
  isFirst: boolean
  isLast: boolean
  onEdit: () => void
  onDelete: () => void
  onMove: (dir: -1 | 1) => void
  dashboardFilters?: ChartFilter[]
  /** Narrow the whole dashboard; absent on shared dashboards */
  onFilter?: (filters: ChartFilter[]) => void
  /** Shown above the title on shared dashboards: the table the chart counts */
  tableName?: string
  /** Copy this chart to a shared dashboard */
  onCopy?: () => void
  /** A small line under the title, e.g. which dashboard filters it skips */
  note?: string
  /** A kept report: no editing, moving or clicking through, only viewing and download */
  readOnly?: boolean
  /** Show edit, move and remove (off on a live dashboard: changes go through a draft) */
  editable?: boolean
}) {
  const [asTable, setAsTable] = useState(false)
  const [historyOpen, setHistoryOpen] = useState(false)
  const boxRef = useRef<HTMLDivElement>(null)
  const [exportOpen, setExportOpen] = useState(false)
  const { nameOf, groupable, kindOf } = useChartColumns(itemType)
  const [menu, setMenu] = useState<BucketClick | null>(null)
  const [showBreakdown, setShowBreakdown] = useState(false)
  const navigate = useNavigate()

  // Drill-down: each step is the chart narrowed to one bar and grouped by another column
  const [drill, setDrill] = useState<DrillStep[]>([])
  const current = drill[drill.length - 1]
  const { data: drilled, error: drillError } = useQuery({
    queryKey: [
      'drill',
      itemType.slug,
      current?.kind,
      JSON.stringify(current?.config),
      dashboardFilters,
    ],
    queryFn: () =>
      previewChart(
        itemType.slug,
        { kind: current!.kind, config: current!.config },
        dashboardFilters
      ),
    enabled: !!current,
  })
  const kind: ChartKind = current?.kind ?? chart.kind
  const config = (
    current ? (drilled?.config ?? current.config) : chart.config
  ) as GroupedChartConfig
  const chartData: ChartData | undefined = current
    ? (drilled?.data ?? (drillError ? { problem: (drillError as Error).message } : undefined))
    : chart.data

  const problem = chartData && 'problem' in chartData ? chartData.problem : null
  const grouped = ['bar', 'pie', 'table', 'trend'].includes(kind)
  const chartFilters = config.filters ?? []

  // What one bar, slice, part or cell stands for: its records, and filters for it
  const selectionOf = (click: BucketClick) => {
    const data = chartData as GroupedChartData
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

  const breakDown = (column: string, add: ChartFilter[], label: string) => {
    const pie = kind === 'pie' && config.measure !== 'avg'
    setDrill([
      ...drill,
      {
        label,
        kind: pie ? 'pie' : 'bar',
        config: {
          group_by: column,
          ...(kindOf(column) === 'date' ? { step: 'month' as const } : {}),
          measure: config.measure ?? 'count',
          ...(config.value_field ? { value_field: config.value_field } : {}),
          filters: [...chartFilters, ...add],
        },
      },
    ])
  }

  let subtitle = ''
  if (!chartData) subtitle = 'Counting…'
  else if (problem) subtitle = 'Needs fixing'
  else if (kind === 'line') {
    const d = chartData as ProgressChartData
    subtitle = d.cumulative ? 'Running total per day' : 'Per day'
  } else if (kind === 'scatter') {
    const d = chartData as ScatterChartData
    subtitle = `${d.y.name} against ${d.x.name}${d.color ? `, coloured by ${d.color.toLowerCase()}` : ''}`
  } else if (kind === 'kpi' || kind === 'note') {
    subtitle = ''
  } else if (kind === 'history') {
    const d = chartData as GroupedChartData
    const split = d.split ? `, by ${d.split.name.toLowerCase()}` : ''
    subtitle = `${measureName(d.measure, d.value_field)} at the end of each day${split} · ${d.records.toLocaleString()} records`
  } else {
    const d = chartData as GroupedChartData
    const by = d.group.step
      ? `${d.group.name.toLowerCase()} (by ${d.group.step})`
      : d.group.name.toLowerCase()
    const split = d.split ? ` and ${d.split.name.toLowerCase()}` : ''
    subtitle = `${measureName(d.measure, d.value_field)} by ${by}${split} · ${d.records.toLocaleString()} records`
  }
  if (kind !== 'note' && chartFilters.length && !problem && !current) {
    subtitle += `${subtitle ? ' · ' : ''}only ${chartFilters.map((f) => describeFilter(nameOf, f)).join('; ')}`
  }

  const onSelect = (click: BucketClick) => setMenu(click)
  const exportCsv = () => {
    setExportOpen(false)
    const csv = chartData && chartCsv(kind, chartData)
    if (!csv) return toast.error('Nothing to export yet')
    downloadCsv(csv, fileName(chart.title, 'csv'))
  }
  const exportPng = async () => {
    setExportOpen(false)
    const box = boxRef.current
    const ok = box ? await downloadChartPng(box, chart.title).catch(() => false) : false
    if (!ok) toast.error('This chart has no picture to save; try CSV')
  }
  const drawable = !asTable && !['kpi', 'table', 'note'].includes(kind) && !problem
  const isNote = chart.kind === 'note'
  const rag = isNote && chartData && 'rag' in chartData ? chartData.rag : null

  const wide = ['line', 'trend', 'table', 'history', 'note'].includes(chart.kind)

  const body = !chartData ? (
    <p className="text-sm text-muted-foreground py-6">Counting…</p>
  ) : problem && !current ? (
    <div className="flex items-center gap-2 text-sm text-warning py-6">
      <AlertTriangle className="h-4 w-4" />
      {problem}{' '}
      <button className="underline" onClick={onEdit}>
        Edit the chart
      </button>
    </div>
  ) : (
    <ChartBody
      kind={kind}
      config={config}
      data={chartData}
      asTable={asTable}
      onSelect={readOnly ? undefined : onSelect}
      onPoint={readOnly ? undefined : (id) => navigate(`/t/${itemType.slug}?view=table&item=${id}`)}
    />
  )

  const picked = menu && grouped && chartData && !problem ? selectionOf(menu) : null

  return (
    <div
      data-chart-card
      className={cn(
        'border rounded-xl p-4 bg-card text-card-foreground min-w-0 group/card relative break-inside-avoid',
        wide && 'lg:col-span-2',
        rag && cn('border-l-4', RAG_STYLES[rag.color].bar)
      )}
    >
      <div className={cn('flex items-start justify-between gap-2', chart.kind !== 'kpi' && 'mb-3')}>
        <div className="min-w-0">
          {tableName && (
            <div className="text-[11px] uppercase tracking-wide text-muted-foreground truncate">
              {tableName}
            </div>
          )}
          <div className={cn('font-medium', chart.kind === 'kpi' ? 'text-sm' : 'truncate')}>
            {chart.title}
          </div>
          {subtitle && (
            <div className="text-xs text-muted-foreground truncate" title={subtitle}>
              {subtitle}
            </div>
          )}
          {note && (
            <div className="text-[11px] text-muted-foreground/80 italic truncate" title={note}>
              {note}
            </div>
          )}
        </div>
        <div
          className={cn(
            'flex shrink-0 transition-opacity group-hover/card:opacity-100 focus-within:opacity-100 print:hidden',
            chart.kind === 'kpi'
              ? 'absolute right-2 top-2 opacity-0 bg-card rounded-md'
              : 'opacity-60'
          )}
        >
          {isNote && !readOnly && (
            <IconButton label="Earlier versions of the text" onClick={() => setHistoryOpen(true)}>
              <History className="h-3.5 w-3.5" />
            </IconButton>
          )}
          {chart.kind !== 'kpi' && chart.kind !== 'table' && !isNote && (
            <IconButton
              label="Show as table"
              onClick={() => setAsTable((v) => !v)}
              active={asTable}
            >
              <Table2 className="h-3.5 w-3.5" />
            </IconButton>
          )}
          <Popover open={exportOpen} onOpenChange={setExportOpen}>
            <Tooltip>
              <TooltipTrigger asChild>
                <PopoverTrigger asChild>
                  <Button variant="ghost" size="icon" className="h-7 w-7" aria-label="Download">
                    <Download className="h-3.5 w-3.5" />
                  </Button>
                </PopoverTrigger>
              </TooltipTrigger>
              <TooltipContent>Download</TooltipContent>
            </Tooltip>
            <PopoverContent align="end" className="w-44 p-1 text-sm">
              {drawable && (
                <button
                  className="w-full text-left px-2 py-1.5 rounded hover:bg-accent"
                  onClick={exportPng}
                >
                  Picture (PNG)
                </button>
              )}
              <button
                className="w-full text-left px-2 py-1.5 rounded hover:bg-accent"
                onClick={exportCsv}
              >
                Numbers (CSV)
              </button>
            </PopoverContent>
          </Popover>
          {onCopy && (
            <IconButton label="Add to a shared dashboard" onClick={onCopy}>
              <LayoutDashboard className="h-3.5 w-3.5" />
            </IconButton>
          )}
          {!readOnly && editable && (
            <>
              <IconButton label="Move earlier" onClick={() => onMove(-1)} disabled={isFirst}>
                <ArrowLeft className="h-3.5 w-3.5" />
              </IconButton>
              <IconButton label="Move later" onClick={() => onMove(1)} disabled={isLast}>
                <ArrowRight className="h-3.5 w-3.5" />
              </IconButton>
              <IconButton label={isNote ? 'Edit commentary' : 'Edit chart'} onClick={onEdit}>
                <Pencil className="h-3.5 w-3.5" />
              </IconButton>
              <IconButton label={isNote ? 'Remove commentary' : 'Remove chart'} onClick={onDelete}>
                <Trash2 className="h-3.5 w-3.5" />
              </IconButton>
            </>
          )}
        </div>
      </div>

      {drill.length > 0 && (
        <nav aria-label="Drill-down" className="flex flex-wrap items-center gap-1 text-xs mb-2">
          <button
            className="text-muted-foreground hover:text-foreground underline"
            onClick={() => setDrill([])}
          >
            {chart.title}
          </button>
          {drill.map((step, i) => (
            <span key={i} className="flex items-center gap-1">
              <ChevronRight className="h-3 w-3 text-muted-foreground" />
              {i === drill.length - 1 ? (
                <span className="font-medium">
                  {step.label} by {nameOf(step.config.group_by).toLowerCase()}
                </span>
              ) : (
                <button
                  className="text-muted-foreground hover:text-foreground underline"
                  onClick={() => setDrill(drill.slice(0, i + 1))}
                >
                  {step.label}
                </button>
              )}
            </span>
          ))}
        </nav>
      )}
      <div className="relative" data-chart-box ref={boxRef}>
        {body}
        {picked && menu && (
          <>
            <div
              className="fixed inset-0 z-20"
              onClick={() => {
                setMenu(null)
                setShowBreakdown(false)
              }}
            />
            <div
              role="menu"
              className="absolute z-30 min-w-52 rounded-md border bg-popover p-1 shadow-lg text-sm"
              style={{ left: Math.max(0, menu.x - 8), top: menu.y + 8 }}
              onKeyDown={(e) => e.key === 'Escape' && setMenu(null)}
            >
              <div className="px-2 py-1 text-xs text-muted-foreground truncate max-w-64">
                {picked.label}
              </div>
              {onFilter && (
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
              )}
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
              <button
                role="menuitem"
                aria-expanded={showBreakdown}
                className="w-full text-left px-2 py-1.5 rounded hover:bg-accent focus:bg-accent outline-none flex items-center justify-between"
                onClick={() => setShowBreakdown((v) => !v)}
              >
                Break down by
                <ChevronRight
                  className={cn('h-3.5 w-3.5 transition-transform', showBreakdown && 'rotate-90')}
                />
              </button>
              {showBreakdown && (
                <div className="max-h-56 overflow-auto border-t mt-1 pt-1">
                  {groupable
                    .filter((c) => c.key !== config.group_by)
                    .map((c) => (
                      <button
                        key={c.key}
                        role="menuitem"
                        className="w-full text-left px-2 py-1 rounded hover:bg-accent focus:bg-accent outline-none text-xs"
                        onClick={() => {
                          setMenu(null)
                          setShowBreakdown(false)
                          breakDown(c.key, picked.add, picked.label)
                        }}
                      >
                        {c.name}
                      </button>
                    ))}
                </div>
              )}
            </div>
          </>
        )}
      </div>
      {isNote && (
        <NoteHistoryDialog chartId={chart.id} open={historyOpen} onOpenChange={setHistoryOpen} />
      )}
    </div>
  )
}
