import { useEffect, useMemo, useState } from 'react'
import { useMutation, useQueryClient } from '@tanstack/react-query'
import { toast } from 'sonner'
import { BarChart3, LineChart, PieChart } from 'lucide-react'
import { createChart, updateChart, ApiRequestError } from '@/api/client'
import type {
  ChartInput,
  ChartKind,
  ChartMeasure,
  DashboardChart,
  GroupedChartConfig,
  ItemTypeWithFields,
  ProgressChartConfig,
  ProgressSeries,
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
  PROGRESS_COLORS,
  SERIES_OPTIONS,
  groupLabel,
  groupableFields,
} from '@/lib/dashboard'

const NUMERIC = ['number', 'unit_number']

const KIND_OPTIONS: { kind: ChartKind; label: string; hint: string; Icon: typeof BarChart3 }[] = [
  { kind: 'bar', label: 'Bar', hint: 'Compare groups', Icon: BarChart3 },
  { kind: 'pie', label: 'Pie', hint: 'Share of the whole', Icon: PieChart },
  { kind: 'line', label: 'Progress', hint: 'Records over time', Icon: LineChart },
]

/** The title a chart gets until the person types their own. */
function suggestTitle(
  itemType: ItemTypeWithFields,
  kind: ChartKind,
  groupBy: string,
  measure: string
): string {
  if (kind === 'line') return `${itemType.name} progress over time`
  if (!groupBy) return ''
  const by = groupLabel(itemType, groupBy).toLowerCase()
  const [op, key] = measure.split(':')
  if (op === 'count') return `${itemType.name} by ${by}`
  const field = itemType.fields.find((f) => f.key === key)
  return `${op === 'sum' ? 'Total' : 'Average'} ${field?.name.toLowerCase() ?? ''} by ${by}`
}

interface ChartDialogProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  itemType: ItemTypeWithFields
  /** Chart to edit; a new chart when absent */
  chart?: DashboardChart | null
}

/** Chart builder: pick the chart type, the column to group by and what to measure. */
export function ChartDialog({ open, onOpenChange, itemType, chart }: ChartDialogProps) {
  const queryClient = useQueryClient()
  const groupable = useMemo(() => groupableFields(itemType), [itemType])
  const numeric = useMemo(
    () => itemType.fields.filter((f) => NUMERIC.includes(f.data_type)),
    [itemType]
  )

  const [kind, setKind] = useState<ChartKind>('bar')
  const [groupBy, setGroupBy] = useState('')
  /** "count", or "sum:<key>" / "avg:<key>" */
  const [measure, setMeasure] = useState('count')
  const [series, setSeries] = useState<ProgressSeries[]>(['created', 'released'])
  const [cumulative, setCumulative] = useState(true)
  const [title, setTitle] = useState('')
  const [titleEdited, setTitleEdited] = useState(false)
  const [errors, setErrors] = useState<Record<string, string>>({})

  // Load the chart being edited, or defaults, each time the dialog opens
  useEffect(() => {
    if (!open) return
    setErrors({})
    if (chart) {
      setKind(chart.kind)
      setTitle(chart.title)
      setTitleEdited(true)
      if (chart.kind === 'line') {
        const c = chart.config as ProgressChartConfig
        setSeries(c.series)
        setCumulative(c.cumulative ?? true)
      } else {
        const c = chart.config as GroupedChartConfig
        setGroupBy(c.group_by)
        setMeasure(c.measure && c.measure !== 'count' ? `${c.measure}:${c.value_field}` : 'count')
      }
    } else {
      setKind('bar')
      setGroupBy(groupable.find((f) => f.data_type === 'enum')?.key ?? LIFECYCLE_KEY)
      setMeasure('count')
      setSeries(['created', 'released'])
      setCumulative(true)
      setTitle('')
      setTitleEdited(false)
    }
  }, [open, chart, groupable])

  // A pie of averages means nothing: fall back to a count
  useEffect(() => {
    if (kind === 'pie' && measure.startsWith('avg:')) setMeasure('count')
  }, [kind, measure])

  const shownTitle = titleEdited ? title : suggestTitle(itemType, kind, groupBy, measure)

  const save = useMutation({
    mutationFn: () => {
      const [op, valueField] = measure.split(':')
      const input: ChartInput = {
        title: shownTitle,
        kind,
        config:
          kind === 'line'
            ? { series, cumulative }
            : {
                group_by: groupBy,
                measure: op as ChartMeasure,
                ...(valueField ? { value_field: valueField } : {}),
              },
      }
      return chart ? updateChart(itemType.slug, chart.id, input) : createChart(itemType.slug, input)
    },
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['dashboard', itemType.slug] })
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
    setSeries((prev) => (prev.includes(key) ? prev.filter((s) => s !== key) : [...prev, key]))

  const canSave =
    shownTitle.trim().length > 0 && (kind === 'line' ? series.length > 0 : groupBy !== '')

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="max-w-lg">
        <DialogHeader>
          <DialogTitle>{chart ? 'Edit chart' : 'Add a chart'}</DialogTitle>
          <DialogDescription>
            Charts count the current records in {itemType.name}, or show progress over time from the
            activity log.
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
            <div className="grid grid-cols-3 gap-2" role="radiogroup" aria-label="Chart type">
              {KIND_OPTIONS.map(({ kind: k, label, hint, Icon }) => (
                <button
                  key={k}
                  type="button"
                  role="radio"
                  aria-checked={kind === k}
                  onClick={() => setKind(k)}
                  className={cn(
                    'rounded-lg border p-3 text-left transition-colors hover:bg-accent',
                    kind === k && 'border-foreground/60 bg-accent'
                  )}
                >
                  <Icon className="h-4 w-4 mb-1.5" />
                  <div className="text-sm font-medium">{label}</div>
                  <div className="text-xs text-muted-foreground">{hint}</div>
                </button>
              ))}
            </div>
          </div>

          {kind === 'line' ? (
            <>
              <div className="space-y-2">
                <Label>Lines to show</Label>
                <div className="flex flex-wrap gap-2">
                  {SERIES_OPTIONS.map(({ key, label }) => (
                    <button
                      key={key}
                      type="button"
                      aria-pressed={series.includes(key)}
                      onClick={() => toggleSeries(key)}
                      className={cn(
                        'flex items-center gap-2 rounded-full border px-3 py-1 text-sm hover:bg-accent',
                        series.includes(key) ? 'bg-accent border-foreground/60' : 'opacity-70'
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
                {errors.series && <p className="text-xs text-destructive">{errors.series}</p>}
              </div>
              <div className="flex items-center justify-between gap-4">
                <div>
                  <Label htmlFor="cumulative">Running total</Label>
                  <p className="text-xs text-muted-foreground">
                    On: how many so far. Off: how many each day.
                  </p>
                </div>
                <Switch id="cumulative" checked={cumulative} onCheckedChange={setCumulative} />
              </div>
            </>
          ) : (
            <>
              <div className="space-y-2">
                <Label htmlFor="group_by">Group records by</Label>
                <Select value={groupBy} onValueChange={setGroupBy}>
                  <SelectTrigger id="group_by">
                    <SelectValue placeholder="Pick a column" />
                  </SelectTrigger>
                  <SelectContent>
                    <SelectItem value={LIFECYCLE_KEY}>Lifecycle state</SelectItem>
                    {groupable.map((f) => (
                      <SelectItem key={f.key} value={f.key}>
                        {f.name}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
                {itemType.fields.find((f) => f.key === groupBy)?.config.allow_multiple && (
                  <p className="text-xs text-muted-foreground">
                    A record linked to several counts once under each.
                  </p>
                )}
                {errors.group_by && <p className="text-xs text-destructive">{errors.group_by}</p>}
              </div>
              <div className="space-y-2">
                <Label htmlFor="measure">Show</Label>
                <Select value={measure} onValueChange={setMeasure}>
                  <SelectTrigger id="measure">
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    <SelectItem value="count">Number of records</SelectItem>
                    {numeric.map((f) => (
                      <SelectItem key={`sum:${f.key}`} value={`sum:${f.key}`}>
                        Total of {f.name}
                      </SelectItem>
                    ))}
                    {kind === 'bar' &&
                      numeric.map((f) => (
                        <SelectItem key={`avg:${f.key}`} value={`avg:${f.key}`}>
                          Average of {f.name}
                        </SelectItem>
                      ))}
                  </SelectContent>
                </Select>
                {(errors.measure || errors.value_field) && (
                  <p className="text-xs text-destructive">{errors.measure || errors.value_field}</p>
                )}
              </div>
            </>
          )}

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
            {errors.title && <p className="text-xs text-destructive">{errors.title}</p>}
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
