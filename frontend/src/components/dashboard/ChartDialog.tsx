import { useEffect, useMemo, useState } from 'react'
import { useMutation, useQueryClient } from '@tanstack/react-query'
import { toast } from 'sonner'
import {
  Activity,
  BarChart3,
  Grid3x3,
  Hash,
  History,
  PieChart,
  ScatterChart,
  TrendingUp,
} from 'lucide-react'
import { createChart, updateChart, ApiRequestError } from '@/api/client'
import type {
  ChartConfig,
  ChartFilter,
  ChartInput,
  ChartKind,
  ChartMeasure,
  DashboardChart,
  DateStep,
  GroupedChartConfig,
  ItemTypeWithFields,
  KpiChartConfig,
  ProgressChartConfig,
  ProgressSeries,
  ScatterChartConfig,
} from '@/api/types'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Switch } from '@/components/ui/switch'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { cn } from '@/lib/utils'
import {
  LIFECYCLE_KEY,
  MEASURE_WORDS,
  PROGRESS_COLORS,
  SERIES_OPTIONS,
  STEP_OPTIONS,
  groupableFields,
} from '@/lib/dashboard'
import { useChartColumns, type ChartColumn, type ChartColumns } from '@/lib/chartColumns'
import { ColumnOptions, FilterChips } from './Filters'
import { ChartPreview } from './ChartPreview'

const NONE = '__none__'

const KIND_OPTIONS: { kind: ChartKind; label: string; hint: string; Icon: typeof BarChart3 }[] = [
  { kind: 'bar', label: 'Bar', hint: 'Compare groups', Icon: BarChart3 },
  { kind: 'pie', label: 'Pie', hint: 'Share of the whole', Icon: PieChart },
  { kind: 'trend', label: 'Trend', hint: 'Along a date column', Icon: TrendingUp },
  { kind: 'table', label: 'Pivot table', hint: 'Rows by columns', Icon: Grid3x3 },
  { kind: 'scatter', label: 'Scatter', hint: 'Two values per record', Icon: ScatterChart },
  { kind: 'kpi', label: 'Number', hint: 'One headline figure', Icon: Hash },
  { kind: 'line', label: 'Progress', hint: 'Created and released', Icon: Activity },
  { kind: 'history', label: 'Over time', hint: 'Values day by day', Icon: History },
]

const HAS_GROUP: ChartKind[] = ['bar', 'pie', 'table', 'trend']
const HAS_SPLIT: ChartKind[] = ['bar', 'table', 'trend']
const HAS_MEASURE: ChartKind[] = ['bar', 'pie', 'table', 'trend', 'kpi', 'history']
/** Field types an "over time" chart can split by (own columns; lifecycle too) */
const HISTORY_GROUP_TYPES = ['text', 'enum', 'boolean']

/** The title a chart gets until the person types their own. */
function suggestTitle(itemType: ItemTypeWithFields, cols: ChartColumns, s: BuilderState): string {
  const name = (key: string) => cols.nameOf(key).toLowerCase()
  const [op, key] = s.measure.split(':')
  const what =
    op === 'count' ? itemType.name : `${MEASURE_WORDS[op as ChartMeasure]} ${key ? name(key) : ''}`
  switch (s.kind) {
    case 'line':
      return `${itemType.name} progress over time`
    case 'kpi':
      return op === 'count' ? `${itemType.name} records` : what
    case 'history':
      return `${what} over time${s.groupBy ? ` by ${name(s.groupBy)}` : ''}`
    case 'scatter':
      return s.xField && s.yField ? `${cols.nameOf(s.yField)} against ${name(s.xField)}` : ''
    default: {
      if (!s.groupBy) return ''
      const split = s.splitBy ? ` and ${name(s.splitBy)}` : ''
      const per = cols.kindOf(s.groupBy) === 'date' ? ` per ${s.step}` : ''
      return `${what} by ${name(s.groupBy)}${split}${per}`
    }
  }
}

interface BuilderState {
  kind: ChartKind
  groupBy: string
  step: DateStep
  splitBy: string
  splitStep: DateStep
  /** "count", or "<measure>:<key>" */
  measure: string
  cumulative: boolean
  series: ProgressSeries[]
  xField: string
  yField: string
  colorBy: string
  filters: ChartFilter[]
}

function stateOf(itemType: ItemTypeWithFields, chart?: DashboardChart | null): BuilderState {
  const base: BuilderState = {
    kind: 'bar',
    groupBy: groupableFields(itemType).find((f) => f.data_type === 'enum')?.key ?? LIFECYCLE_KEY,
    step: 'month',
    splitBy: '',
    splitStep: 'month',
    measure: 'count',
    cumulative: false,
    series: ['created', 'released'],
    xField: '',
    yField: '',
    colorBy: '',
    filters: [],
  }
  if (!chart) return base
  const c = chart.config as GroupedChartConfig & ScatterChartConfig & ProgressChartConfig
  return {
    ...base,
    kind: chart.kind,
    groupBy: c.group_by ?? base.groupBy,
    step: c.step ?? 'month',
    splitBy: c.split_by ?? '',
    splitStep: c.split_step ?? 'month',
    measure: c.measure && c.measure !== 'count' ? `${c.measure}:${c.value_field}` : 'count',
    cumulative: chart.kind === 'line' ? (c.cumulative ?? true) : !!c.cumulative,
    series: c.series ?? base.series,
    xField: c.x_field ?? '',
    yField: c.y_field ?? '',
    colorBy: c.color_by ?? '',
    filters: c.filters ?? [],
  }
}

function configOf(s: BuilderState): ChartConfig {
  if (s.kind === 'line') return { series: s.series, cumulative: s.cumulative }
  const [op, valueField] = s.measure.split(':')
  const measure = {
    measure: op as ChartMeasure,
    ...(valueField ? { value_field: valueField } : {}),
  }
  const filters = s.filters.length ? { filters: s.filters } : {}
  if (s.kind === 'scatter') {
    return {
      x_field: s.xField,
      y_field: s.yField,
      ...(s.colorBy ? { color_by: s.colorBy } : {}),
      ...filters,
    } satisfies ScatterChartConfig
  }
  if (s.kind === 'kpi') return { ...measure, ...filters } satisfies KpiChartConfig
  if (s.kind === 'history') {
    return {
      ...(s.groupBy ? { group_by: s.groupBy } : {}),
      ...measure,
      ...filters,
    } as GroupedChartConfig
  }
  return {
    group_by: s.groupBy,
    step: s.step,
    ...(s.splitBy && s.kind !== 'pie' ? { split_by: s.splitBy, split_step: s.splitStep } : {}),
    ...measure,
    ...(s.kind === 'trend' ? { cumulative: s.cumulative } : {}),
    ...filters,
  } satisfies GroupedChartConfig
}

interface ChartDialogProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  itemType: ItemTypeWithFields
  /** Chart to edit; a new chart when absent */
  chart?: DashboardChart | null
  /** Where to save instead of the table's own dashboard (shared dashboards) */
  saveTo?: (input: ChartInput) => Promise<unknown>
}

/** Chart builder: pick the chart type, the columns it uses, what to measure and which records count. */
export function ChartDialog({ open, onOpenChange, itemType, chart, saveTo }: ChartDialogProps) {
  const queryClient = useQueryClient()
  const cols = useChartColumns(itemType)
  const { groupable, numbers: numeric, dates } = cols
  const isDate = (key: string) => cols.kindOf(key) === 'date'
  // "Over time" reads the activity log: only this table's own columns
  const { historyGroups, historyNumbers } = useMemo(() => {
    const typeOf = (key: string) => itemType.fields.find((f) => f.key === key)?.data_type ?? ''
    return {
      historyGroups: groupable.filter(
        (c) => c.key === LIFECYCLE_KEY || HISTORY_GROUP_TYPES.includes(typeOf(c.key))
      ),
      historyNumbers: numeric.filter((c) => ['number', 'unit_number'].includes(typeOf(c.key))),
    }
  }, [itemType.fields, groupable, numeric])

  const [s, setS] = useState<BuilderState>(() => stateOf(itemType, chart))
  const [title, setTitle] = useState('')
  const [titleEdited, setTitleEdited] = useState(false)
  const [errors, setErrors] = useState<Record<string, string>>({})
  const set = (patch: Partial<BuilderState>) => setS((prev) => ({ ...prev, ...patch }))

  // Load the chart being edited, or defaults, each time the dialog opens
  useEffect(() => {
    if (!open) return
    setErrors({})
    setS(stateOf(itemType, chart))
    setTitle(chart?.title ?? '')
    setTitleEdited(!!chart)
  }, [open, chart, itemType])

  // Keep choices valid for the chart type
  useEffect(() => {
    const [op] = s.measure.split(':')
    if (s.kind === 'pie' && op !== 'count' && op !== 'sum') set({ measure: 'count' })
    if (s.kind === 'trend' && cols.kindOf(s.groupBy) !== 'date' && dates[0])
      set({ groupBy: dates[0].key })
    if (s.kind === 'history') {
      if (s.groupBy && !historyGroups.some((c) => c.key === s.groupBy)) set({ groupBy: '' })
      const [, key] = s.measure.split(':')
      if (key && !historyNumbers.some((c) => c.key === key)) set({ measure: 'count' })
    }
    if (s.kind === 'scatter') {
      const axes = [...numeric, ...dates]
      if (!s.xField && axes[0]) set({ xField: (dates[0] ?? axes[0]).key })
      if (!s.yField && numeric[0]) set({ yField: numeric[0].key })
    }
  }, [
    s.kind,
    s.measure,
    s.groupBy,
    s.xField,
    s.yField,
    cols,
    dates,
    numeric,
    historyGroups,
    historyNumbers,
  ])

  const shownTitle = titleEdited ? title : suggestTitle(itemType, cols, s)

  const save = useMutation({
    mutationFn: () => {
      const input: ChartInput = { title: shownTitle, kind: s.kind, config: configOf(s) }
      if (saveTo) return saveTo(input)
      return chart ? updateChart(itemType.slug, chart.id, input) : createChart(itemType.slug, input)
    },
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['dashboard', itemType.slug] })
      queryClient.invalidateQueries({ queryKey: ['sharedDashboard'] })
      toast.success(chart ? 'Chart updated' : 'Chart added')
      onOpenChange(false)
    },
    onError: (error: Error) => {
      if (error instanceof ApiRequestError && error.details) {
        setErrors(error.details as Record<string, string>)
      }
      toast.error(error.message)
    },
  })

  const toggleSeries = (key: ProgressSeries) =>
    set({ series: s.series.includes(key) ? s.series.filter((x) => x !== key) : [...s.series, key] })

  const groupChoices = s.kind === 'trend' ? dates : groupable
  const [op] = s.measure.split(':')
  const canSave =
    shownTitle.trim().length > 0 &&
    (s.kind === 'line'
      ? s.series.length > 0
      : s.kind === 'scatter'
        ? !!s.xField && !!s.yField
        : s.kind === 'kpi' || s.kind === 'history' || s.groupBy !== '')

  const columnSelect = (
    id: string,
    value: string,
    onChange: (v: string) => void,
    options: ChartColumn[],
    optional?: string
  ) => (
    <Select
      value={value || (optional ? NONE : '')}
      onValueChange={(v) => onChange(v === NONE ? '' : v)}
    >
      <SelectTrigger id={id}>
        <SelectValue placeholder="Pick a column" />
      </SelectTrigger>
      <SelectContent className="max-h-80">
        {optional && <SelectItem value={NONE}>{optional}</SelectItem>}
        <ColumnOptions columns={options} />
      </SelectContent>
    </Select>
  )

  const stepSelect = (id: string, value: DateStep, onChange: (v: DateStep) => void) => (
    <Select value={value} onValueChange={(v) => onChange(v as DateStep)}>
      <SelectTrigger id={id} className="w-32 shrink-0" aria-label="Date step">
        <SelectValue />
      </SelectTrigger>
      <SelectContent>
        {STEP_OPTIONS.map((o) => (
          <SelectItem key={o.value} value={o.value}>
            By {o.label.toLowerCase()}
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  )

  const error = (...keys: string[]) => {
    const e = keys.map((k) => errors[k]).find(Boolean)
    return e ? <p className="text-xs text-destructive">{e}</p> : null
  }

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="max-w-2xl max-h-[90vh] overflow-y-auto">
        <DialogHeader>
          <DialogTitle>{chart ? 'Edit chart' : 'Add a chart'}</DialogTitle>
          <DialogDescription>
            Charts work over the current records in {itemType.name}. Progress uses the activity log.
          </DialogDescription>
        </DialogHeader>

        <form
          className="space-y-5"
          onSubmit={(e) => {
            e.preventDefault()
            if (canSave) save.mutate()
          }}
        >
          <div className="space-y-2">
            <Label>Chart type</Label>
            <div className="grid grid-cols-4 gap-2" role="radiogroup" aria-label="Chart type">
              {KIND_OPTIONS.map(({ kind: k, label, hint, Icon }) => {
                const disabled =
                  (k === 'trend' && dates.length === 0) ||
                  (k === 'scatter' && (numeric.length === 0 || numeric.length + dates.length < 2))
                return (
                  <button
                    key={k}
                    type="button"
                    role="radio"
                    aria-checked={s.kind === k}
                    disabled={disabled}
                    title={
                      disabled
                        ? k === 'trend'
                          ? 'Add a date column first'
                          : 'Needs two number or date columns'
                        : undefined
                    }
                    onClick={() => set({ kind: k, cumulative: k === 'line' })}
                    className={cn(
                      'rounded-lg border p-2.5 text-left transition-colors hover:bg-accent disabled:opacity-40 disabled:hover:bg-transparent',
                      s.kind === k && 'border-foreground/60 bg-accent'
                    )}
                  >
                    <Icon className="h-4 w-4 mb-1" />
                    <div className="text-sm font-medium">{label}</div>
                    <div className="text-xs text-muted-foreground leading-tight">{hint}</div>
                  </button>
                )
              })}
            </div>
          </div>

          {s.kind === 'line' && (
            <>
              <div className="space-y-2">
                <Label>Lines to show</Label>
                <div className="flex flex-wrap gap-2">
                  {SERIES_OPTIONS.map(({ key, label }) => (
                    <button
                      key={key}
                      type="button"
                      aria-pressed={s.series.includes(key)}
                      onClick={() => toggleSeries(key)}
                      className={cn(
                        'flex items-center gap-2 rounded-full border px-3 py-1 text-sm hover:bg-accent',
                        s.series.includes(key) ? 'bg-accent border-foreground/60' : 'opacity-70'
                      )}
                    >
                      <span
                        className="h-0.5 w-3 rounded"
                        style={{ background: PROGRESS_COLORS[key] }}
                      />
                      {label}
                    </button>
                  ))}
                </div>
                {error('series')}
              </div>
              <RunningTotal
                checked={s.cumulative}
                onChange={(v) => set({ cumulative: v })}
                per="day"
              />
            </>
          )}

          {HAS_GROUP.includes(s.kind) && (
            <div className="grid sm:grid-cols-2 gap-4">
              <div className="space-y-2">
                <Label htmlFor="group_by">
                  {s.kind === 'trend' ? 'Along' : s.kind === 'table' ? 'Rows' : 'Group by'}
                </Label>
                <div className="flex gap-2">
                  {columnSelect('group_by', s.groupBy, (v) => set({ groupBy: v }), groupChoices)}
                  {isDate(s.groupBy) && stepSelect('step', s.step, (v) => set({ step: v }))}
                </div>
                {itemType.fields.find((f) => f.key === s.groupBy)?.config.allow_multiple && (
                  <p className="text-xs text-muted-foreground">
                    A record linked to several counts under each.
                  </p>
                )}
                {error('group_by', 'step')}
              </div>
              {HAS_SPLIT.includes(s.kind) && (
                <div className="space-y-2">
                  <Label htmlFor="split_by">
                    {s.kind === 'table'
                      ? 'Columns'
                      : s.kind === 'trend'
                        ? 'One line per'
                        : 'Split bars by'}
                  </Label>
                  <div className="flex gap-2">
                    {columnSelect(
                      'split_by',
                      s.splitBy,
                      (v) => set({ splitBy: v }),
                      groupable,
                      'Nothing'
                    )}
                    {isDate(s.splitBy) &&
                      stepSelect('split_step', s.splitStep, (v) => set({ splitStep: v }))}
                  </div>
                  {error('split_by', 'split_step')}
                </div>
              )}
            </div>
          )}

          {s.kind === 'scatter' && (
            <div className="grid sm:grid-cols-3 gap-4">
              <div className="space-y-2">
                <Label htmlFor="x_field">Across</Label>
                {columnSelect('x_field', s.xField, (v) => set({ xField: v }), [
                  ...dates,
                  ...numeric,
                ])}
                {error('x_field')}
              </div>
              <div className="space-y-2">
                <Label htmlFor="y_field">Up the side</Label>
                {columnSelect('y_field', s.yField, (v) => set({ yField: v }), [
                  ...numeric,
                  ...dates,
                ])}
                {error('y_field')}
              </div>
              <div className="space-y-2">
                <Label htmlFor="color_by">Colour by</Label>
                {columnSelect(
                  'color_by',
                  s.colorBy,
                  (v) => set({ colorBy: v }),
                  groupable,
                  'Nothing'
                )}
                {error('color_by')}
              </div>
            </div>
          )}

          {s.kind === 'history' && (
            <div className="space-y-2">
              <Label htmlFor="group_by">One line per</Label>
              {columnSelect(
                'group_by',
                s.groupBy,
                (v) => set({ groupBy: v }),
                historyGroups,
                'Nothing (one line)'
              )}
              <p className="text-xs text-muted-foreground">
                Rebuilt from the activity log, so it shows past days too. Windchill tables change
                with each sync. Conditions pick records by their values today.
              </p>
              {error('group_by')}
            </div>
          )}

          {HAS_MEASURE.includes(s.kind) && (
            <div className="space-y-2">
              <Label htmlFor="measure">Show</Label>
              <Select value={s.measure} onValueChange={(v) => set({ measure: v })}>
                <SelectTrigger id="measure">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem value="count">Number of records</SelectItem>
                  {(['sum', 'avg', 'min', 'max'] as const)
                    .filter((m) => s.kind !== 'pie' || m === 'sum')
                    .flatMap((m) =>
                      (s.kind === 'history' ? historyNumbers : numeric).map((f) => (
                        <SelectItem key={`${m}:${f.key}`} value={`${m}:${f.key}`}>
                          {MEASURE_WORDS[m]} {f.name.toLowerCase()}
                        </SelectItem>
                      ))
                    )}
                </SelectContent>
              </Select>
              {error('measure', 'value_field')}
            </div>
          )}

          {s.kind === 'trend' && (op === 'count' || op === 'sum') && (
            <RunningTotal
              checked={s.cumulative}
              onChange={(v) => set({ cumulative: v })}
              per={s.step}
            />
          )}

          {s.kind !== 'line' && (
            <div className="space-y-2">
              <Label>Only count records where</Label>
              <FilterChips
                itemType={itemType}
                filters={s.filters}
                onChange={(filters) => set({ filters })}
                addLabel={s.filters.length ? 'Add condition' : 'All records (add a condition)'}
              />
              {error('filters')}
            </div>
          )}

          <ChartPreview
            slug={itemType.slug}
            kind={s.kind}
            config={configOf(s)}
            enabled={
              s.kind === 'line'
                ? s.series.length > 0
                : s.kind === 'scatter'
                  ? !!s.xField && !!s.yField
                  : s.kind === 'kpi' || s.kind === 'history' || s.groupBy !== ''
            }
          />

          <div className="space-y-2">
            <Label htmlFor="chart_title">Title</Label>
            <Input
              id="chart_title"
              value={shownTitle}
              maxLength={120}
              onChange={(e) => {
                setTitle(e.target.value)
                setTitleEdited(true)
              }}
            />
            {error('title', 'kind', 'cumulative')}
          </div>

          <DialogFooter>
            <Button type="button" variant="outline" onClick={() => onOpenChange(false)}>
              Cancel
            </Button>
            <Button type="submit" disabled={!canSave || save.isPending}>
              {chart ? 'Save chart' : 'Add chart'}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}

function RunningTotal({
  checked,
  onChange,
  per,
}: {
  checked: boolean
  onChange: (v: boolean) => void
  per: string
}) {
  return (
    <div className="flex items-center justify-between gap-4">
      <div>
        <Label htmlFor="cumulative">Running total</Label>
        <p className="text-xs text-muted-foreground">
          On: how many so far. Off: how many each {per}.
        </p>
      </div>
      <Switch id="cumulative" checked={checked} onCheckedChange={onChange} />
    </div>
  )
}
