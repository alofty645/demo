import { useEffect, useMemo, useRef, useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { toast } from 'sonner'
import { Plus, Trash2 } from 'lucide-react'
import {
  ApiRequestError,
  createChart,
  listItemTypes,
  listNoteVersions,
  updateChart,
} from '@/api/client'
import type {
  ChartInput,
  ChartMeasure,
  DashboardChart,
  ItemTypeWithFields,
  NoteConfig,
  NoteValue,
  RagColor,
  RagOperator,
  RagRule,
} from '@/api/types'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Textarea } from '@/components/ui/textarea'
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
import { MEASURE_WORDS } from '@/lib/dashboard'
import { useChartColumns } from '@/lib/chartColumns'
import { cn } from '@/lib/utils'
import { FilterChips } from './Filters'
import { ChartPreview } from './ChartPreview'
import { OPERATOR_SYMBOLS, RAG_STYLES, splitText } from '@/lib/notes'

const NONE = '__none__'
const NAME_RE = /^[a-z][a-z0-9_]{0,31}$/

/** A value's measure in one picker: "count", "percent" or "<measure>:<column key>". */
function measureKey(v: NoteValue) {
  return v.measure === 'count' || v.measure === 'percent'
    ? v.measure
    : `${v.measure}:${v.value_field ?? ''}`
}

/** Turn "Released parts" into "released_parts". */
function toName(s: string) {
  const n = s
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '_')
    .replace(/^[^a-z]+|_+$/g, '')
  return n.slice(0, 32)
}

function nextName(values: NoteValue[], base: string) {
  const names = new Set(values.map((v) => v.name))
  if (!names.has(base)) return base
  for (let i = 2; ; i++) if (!names.has(`${base}_${i}`)) return `${base}_${i}`
}

interface NoteDialogProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  /** The table whose dashboard holds the block (its preview endpoint is used) */
  hostSlug: string
  /** Table a new value counts first */
  defaultTable: string
  /** Block to edit; a new one when absent */
  chart?: DashboardChart | null
  /** Where to save instead of the table's own dashboard (shared dashboards) */
  saveTo?: (input: ChartInput) => Promise<unknown>
}

/** Commentary editor: text with {named} live values, and rules that colour it red, amber or green. */
export function NoteDialog({
  open,
  onOpenChange,
  hostSlug,
  defaultTable,
  chart,
  saveTo,
}: NoteDialogProps) {
  const queryClient = useQueryClient()
  const { data: itemTypes = [] } = useQuery({ queryKey: ['itemTypes'], queryFn: listItemTypes })
  const textRef = useRef<HTMLTextAreaElement>(null)

  const [title, setTitle] = useState('')
  const [text, setText] = useState('')
  const [values, setValues] = useState<NoteValue[]>([])
  const [rules, setRules] = useState<RagRule[]>([])
  const [defaultColor, setDefaultColor] = useState<RagColor | ''>('')
  const [errors, setErrors] = useState<Record<string, string>>({})

  useEffect(() => {
    if (!open) return
    const c = chart?.config as NoteConfig | undefined
    setErrors({})
    setTitle(chart?.title ?? '')
    setText(c?.text ?? '')
    setValues(c?.values ?? [{ name: 'records', table: defaultTable, measure: 'count' }])
    setRules(c?.rag_rules ?? [])
    setDefaultColor(c?.default_color ?? '')
  }, [open, chart, defaultTable])

  const config: NoteConfig = useMemo(
    () => ({
      text,
      values,
      rag_rules: rules,
      default_color: defaultColor || null,
    }),
    [text, values, rules, defaultColor]
  )

  const names = values.map((v) => v.name)
  const used = new Set(splitText(text).flatMap((p) => (p.name ? [p.name] : [])))
  const unknown = [...used].filter((n) => !names.includes(n))
  const badNames = values.filter((v) => !NAME_RE.test(v.name))
  const canSave =
    title.trim().length > 0 && text.trim().length > 0 && !unknown.length && !badNames.length

  const insert = (name: string) => {
    const box = textRef.current
    const token = `{${name}}`
    if (!box) return setText((t) => t + token)
    const start = box.selectionStart ?? text.length
    const end = box.selectionEnd ?? text.length
    setText(text.slice(0, start) + token + text.slice(end))
    requestAnimationFrame(() => {
      box.focus()
      box.setSelectionRange(start + token.length, start + token.length)
    })
  }

  const setValue = (i: number, patch: Partial<NoteValue>) =>
    setValues((vs) => vs.map((v, j) => (j === i ? { ...v, ...patch } : v)))

  const renameValue = (i: number, name: string) => {
    const old = values[i].name
    setValue(i, { name })
    // Keep the text and rules pointing at the value
    if (old && NAME_RE.test(name)) {
      setText((t) => t.split(`{${old}}`).join(`{${name}}`))
      setRules((rs) => rs.map((r) => (r.value === old ? { ...r, value: name } : r)))
    }
  }

  const save = useMutation({
    mutationFn: () => {
      const input: ChartInput = { title: title.trim(), kind: 'note', config }
      if (saveTo) return saveTo(input)
      return chart ? updateChart(hostSlug, chart.id, input) : createChart(hostSlug, input)
    },
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['dashboard', hostSlug] })
      queryClient.invalidateQueries({ queryKey: ['sharedDashboard'] })
      if (chart) queryClient.invalidateQueries({ queryKey: ['noteVersions', chart.id] })
      toast.success(chart ? 'Commentary updated' : 'Commentary added')
      onOpenChange(false)
    },
    onError: (error: Error) => {
      if (error instanceof ApiRequestError && error.details) {
        setErrors(error.details as Record<string, string>)
      }
      toast.error(error.message)
    },
  })

  const errorList = Object.entries(errors)

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="max-w-3xl max-h-[90vh] overflow-y-auto">
        <DialogHeader>
          <DialogTitle>{chart ? 'Edit commentary' : 'Add commentary'}</DialogTitle>
          <DialogDescription>
            Write the status in your own words. Put live numbers in with {'{name}'}: they are worked
            out each time the dashboard opens, so the text never goes stale.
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
            <Label htmlFor="note_title">Title</Label>
            <Input
              id="note_title"
              value={title}
              maxLength={120}
              placeholder="Programme status"
              onChange={(e) => setTitle(e.target.value)}
            />
          </div>

          <div className="space-y-2">
            <div className="flex items-center justify-between gap-2">
              <Label htmlFor="note_text">Text</Label>
              <div className="flex flex-wrap gap-1 justify-end">
                {values
                  .filter((v) => NAME_RE.test(v.name))
                  .map((v) => (
                    <button
                      key={v.name}
                      type="button"
                      onClick={() => insert(v.name)}
                      className="rounded border px-1.5 py-0.5 text-xs font-mono hover:bg-accent"
                      title="Put this value in the text"
                    >
                      {`{${v.name}}`}
                    </button>
                  ))}
              </div>
            </div>
            <Textarea
              id="note_text"
              ref={textRef}
              rows={4}
              maxLength={4000}
              value={text}
              placeholder="{released_pct} of parts released; {open_cns} change notices still open. Supplier qualification is the main risk this month."
              onChange={(e) => setText(e.target.value)}
            />
            {unknown.length > 0 && (
              <p className="text-xs text-warning">
                No value named {unknown.map((n) => `{${n}}`).join(', ')}. Add it below or fix the
                spelling.
              </p>
            )}
          </div>

          <div className="space-y-2">
            <div className="flex items-center justify-between">
              <Label>Live values</Label>
              <Button
                type="button"
                size="sm"
                variant="outline"
                disabled={values.length >= 12}
                onClick={() =>
                  setValues((vs) => [
                    ...vs,
                    { name: nextName(vs, 'value'), table: defaultTable, measure: 'count' },
                  ])
                }
              >
                <Plus className="h-3.5 w-3.5 mr-1" />
                Add value
              </Button>
            </div>
            {values.length === 0 && (
              <p className="text-sm text-muted-foreground">
                No live values: the text is shown as written.
              </p>
            )}
            {values.map((v, i) => (
              <ValueRow
                key={i}
                index={i}
                value={v}
                itemTypes={itemTypes}
                errors={errors}
                badName={!NAME_RE.test(v.name)}
                onRename={(name) => renameValue(i, name)}
                onChange={(patch) => setValue(i, patch)}
                onRemove={() => setValues((vs) => vs.filter((_, j) => j !== i))}
              />
            ))}
          </div>

          <div className="space-y-2">
            <div className="flex items-center justify-between">
              <div>
                <Label>Red / amber / green</Label>
                <p className="text-xs text-muted-foreground">
                  Rules are checked top to bottom; the first that matches sets the colour.
                </p>
              </div>
              <Button
                type="button"
                size="sm"
                variant="outline"
                disabled={!names.length || rules.length >= 10}
                onClick={() =>
                  setRules((rs) => [
                    ...rs,
                    { value: names[0], operator: 'gt', threshold: 0, color: 'red' },
                  ])
                }
              >
                <Plus className="h-3.5 w-3.5 mr-1" />
                Add rule
              </Button>
            </div>
            {rules.map((r, i) => (
              <div key={i} className="flex flex-wrap items-center gap-2">
                <span className="text-sm text-muted-foreground w-10">
                  {i === 0 ? 'If' : 'Else if'}
                </span>
                <Select
                  value={r.value}
                  onValueChange={(value) =>
                    setRules((rs) => rs.map((x, j) => (j === i ? { ...x, value } : x)))
                  }
                >
                  <SelectTrigger className="w-44 font-mono" aria-label="Value">
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    {names.map((n) => (
                      <SelectItem key={n} value={n} className="font-mono">
                        {n}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
                <Select
                  value={r.operator}
                  onValueChange={(operator) =>
                    setRules((rs) =>
                      rs.map((x, j) => (j === i ? { ...x, operator: operator as RagOperator } : x))
                    )
                  }
                >
                  <SelectTrigger className="w-16" aria-label="Comparison">
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    {Object.entries(OPERATOR_SYMBOLS).map(([op, sym]) => (
                      <SelectItem key={op} value={op}>
                        {sym}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
                <Input
                  type="number"
                  step="any"
                  className="w-28"
                  aria-label="Threshold"
                  value={Number.isFinite(r.threshold) ? r.threshold : ''}
                  onChange={(e) =>
                    setRules((rs) =>
                      rs.map((x, j) =>
                        j === i ? { ...x, threshold: parseFloat(e.target.value) } : x
                      )
                    )
                  }
                />
                <span className="text-sm text-muted-foreground">then</span>
                <ColorSelect
                  value={r.color}
                  onChange={(color) =>
                    setRules((rs) => rs.map((x, j) => (j === i ? { ...x, color } : x)))
                  }
                />
                <Button
                  type="button"
                  size="icon"
                  variant="ghost"
                  className="h-8 w-8"
                  aria-label="Remove rule"
                  onClick={() => setRules((rs) => rs.filter((_, j) => j !== i))}
                >
                  <Trash2 className="h-3.5 w-3.5" />
                </Button>
              </div>
            ))}
            <div className="flex items-center gap-2">
              <span className="text-sm text-muted-foreground">
                {rules.length ? 'Otherwise' : 'Colour'}
              </span>
              <ColorSelect value={defaultColor} onChange={setDefaultColor} allowNone />
            </div>
            {percentHint(values, rules)}
          </div>

          <ChartPreview slug={hostSlug} kind="note" config={config} enabled={text.trim() !== ''} />

          {errorList.length > 0 && (
            <ul className="text-xs text-destructive space-y-0.5">
              {errorList.map(([k, m]) => (
                <li key={k}>{m}</li>
              ))}
            </ul>
          )}

          <DialogFooter>
            <Button type="button" variant="outline" onClick={() => onOpenChange(false)}>
              Cancel
            </Button>
            <Button type="submit" disabled={!canSave || save.isPending}>
              {chart ? 'Save commentary' : 'Add commentary'}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}

/** Percent values compare as 0-100, which people sometimes type as 0.8. */
function percentHint(values: NoteValue[], rules: RagRule[]) {
  const pct = new Set(values.filter((v) => v.measure === 'percent').map((v) => v.name))
  if (
    !rules.some((r) => pct.has(r.value) && Math.abs(r.threshold) > 0 && Math.abs(r.threshold) < 1)
  )
    return null
  return (
    <p className="text-xs text-warning">Percentages are compared out of 100: type 80 for 80%.</p>
  )
}

function ColorSelect<T extends RagColor | ''>({
  value,
  onChange,
  allowNone,
}: {
  value: T
  onChange: (c: T) => void
  allowNone?: boolean
}) {
  return (
    <Select value={value || NONE} onValueChange={(v) => onChange((v === NONE ? '' : v) as T)}>
      <SelectTrigger className="w-32" aria-label="Colour">
        <SelectValue />
      </SelectTrigger>
      <SelectContent>
        {allowNone && <SelectItem value={NONE}>No flag</SelectItem>}
        {(['red', 'amber', 'green'] as const).map((c) => (
          <SelectItem key={c} value={c}>
            <span className="inline-flex items-center gap-2">
              <span className={cn('h-2 w-2 rounded-full', RAG_STYLES[c].dot)} />
              {RAG_STYLES[c].label}
            </span>
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  )
}

function ValueRow({
  index,
  value,
  itemTypes,
  errors,
  badName,
  onRename,
  onChange,
  onRemove,
}: {
  index: number
  value: NoteValue
  itemTypes: ItemTypeWithFields[]
  errors: Record<string, string>
  badName: boolean
  onRename: (name: string) => void
  onChange: (patch: Partial<NoteValue>) => void
  onRemove: () => void
}) {
  const itemType = itemTypes.find((t) => t.slug === value.table)
  const err = (k: string) => errors[`values.${index}.${k}`]
  const rowErrors = Object.entries(errors).filter(([k]) => k.startsWith(`values.${index}.`))

  return (
    <div className="rounded-lg border p-3 space-y-2">
      <div className="flex flex-wrap items-center gap-2">
        <span className="text-sm font-mono text-muted-foreground">{'{'}</span>
        <Input
          className={cn('w-40 font-mono h-8', (badName || err('name')) && 'border-destructive')}
          aria-label="Value name"
          value={value.name}
          maxLength={32}
          onChange={(e) => onRename(e.target.value.toLowerCase())}
          onBlur={(e) => !NAME_RE.test(e.target.value) && onRename(toName(e.target.value))}
        />
        <span className="text-sm font-mono text-muted-foreground">{'}'}</span>
        <span className="text-sm text-muted-foreground">is</span>
        {itemType ? (
          <MeasureSelect itemType={itemType} value={value} onChange={onChange} />
        ) : (
          <span className="text-sm text-warning">Pick a table</span>
        )}
        <span className="text-sm text-muted-foreground">in</span>
        <Select
          value={value.table}
          onValueChange={(table) =>
            onChange({
              table,
              measure: value.measure === 'percent' ? 'percent' : 'count',
              value_field: undefined,
              filters: [],
              of_filters: [],
            })
          }
        >
          <SelectTrigger className="w-44 h-8" aria-label="Table">
            <SelectValue placeholder="Table" />
          </SelectTrigger>
          <SelectContent>
            {itemTypes.map((t) => (
              <SelectItem key={t.slug} value={t.slug}>
                {t.name}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
        <Select
          value={String(value.places ?? NONE)}
          onValueChange={(p) => onChange({ places: p === NONE ? undefined : Number(p) })}
        >
          <SelectTrigger className="w-36 h-8" aria-label="Decimals">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            <SelectItem value={NONE}>Auto decimals</SelectItem>
            {[0, 1, 2, 3].map((p) => (
              <SelectItem key={p} value={String(p)}>
                {p} decimals
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
        <Button
          type="button"
          size="icon"
          variant="ghost"
          className="h-8 w-8 ml-auto"
          aria-label="Remove value"
          onClick={onRemove}
        >
          <Trash2 className="h-3.5 w-3.5" />
        </Button>
      </div>
      {badName && (
        <p className="text-xs text-warning">
          Names use small letters, digits and _ and start with a letter.
        </p>
      )}
      {itemType && (
        <>
          <div className="flex items-start gap-2">
            <span className="text-xs text-muted-foreground pt-1.5 w-24 shrink-0">
              {value.measure === 'percent' ? 'Share where' : 'Only where'}
            </span>
            <FilterChips
              itemType={itemType}
              filters={value.filters ?? []}
              onChange={(filters) => onChange({ filters })}
              addLabel={(value.filters ?? []).length ? 'Add condition' : 'All records'}
            />
          </div>
          {value.measure === 'percent' && (
            <div className="flex items-start gap-2">
              <span className="text-xs text-muted-foreground pt-1.5 w-24 shrink-0">Out of</span>
              <FilterChips
                itemType={itemType}
                filters={value.of_filters ?? []}
                onChange={(of_filters) => onChange({ of_filters })}
                addLabel={(value.of_filters ?? []).length ? 'Add condition' : 'All records'}
              />
            </div>
          )}
        </>
      )}
      {rowErrors.length > 0 && (
        <p className="text-xs text-destructive">{rowErrors.map(([, m]) => m).join(' · ')}</p>
      )}
    </div>
  )
}

function MeasureSelect({
  itemType,
  value,
  onChange,
}: {
  itemType: ItemTypeWithFields
  value: NoteValue
  onChange: (patch: Partial<NoteValue>) => void
}) {
  const { numbers } = useChartColumns(itemType)
  return (
    <Select
      value={measureKey(value)}
      onValueChange={(k) => {
        if (k === 'count' || k === 'percent') onChange({ measure: k, value_field: undefined })
        else {
          const [m, field] = k.split(':')
          onChange({ measure: m as ChartMeasure, value_field: field })
        }
      }}
    >
      <SelectTrigger className="w-56 h-8" aria-label="What to show">
        <SelectValue />
      </SelectTrigger>
      <SelectContent className="max-h-80">
        <SelectItem value="count">Number of records</SelectItem>
        <SelectItem value="percent">Percent of records</SelectItem>
        {(['sum', 'avg', 'min', 'max'] as const).flatMap((m) =>
          numbers.map((f) => (
            <SelectItem key={`${m}:${f.key}`} value={`${m}:${f.key}`}>
              {MEASURE_WORDS[m]} {f.name.toLowerCase()}
            </SelectItem>
          ))
        )}
      </SelectContent>
    </Select>
  )
}

/** Earlier versions of a commentary block's text, newest first. */
export function NoteHistoryDialog({
  chartId,
  open,
  onOpenChange,
}: {
  chartId: string
  open: boolean
  onOpenChange: (open: boolean) => void
}) {
  const { data, isLoading } = useQuery({
    queryKey: ['noteVersions', chartId],
    queryFn: () => listNoteVersions(chartId),
    enabled: open,
  })
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="max-w-xl max-h-[85vh] overflow-y-auto">
        <DialogHeader>
          <DialogTitle>Earlier versions</DialogTitle>
          <DialogDescription>
            Each save keeps the text as written, with who saved it. Values show as {'{name}'}{' '}
            because the numbers are worked out live.
          </DialogDescription>
        </DialogHeader>
        {isLoading ? (
          <p className="text-sm text-muted-foreground">Loading…</p>
        ) : !data?.length ? (
          <p className="text-sm text-muted-foreground">No saved versions yet.</p>
        ) : (
          <ol className="space-y-3">
            {data.map((v, i) => (
              <li key={i} className="rounded-lg border p-3 space-y-1">
                <div className="text-xs text-muted-foreground flex justify-between gap-2">
                  <span>
                    {v.saved_by}
                    {i === 0 && ' · current'}
                  </span>
                  <span>{new Date(v.saved_at).toLocaleString()}</span>
                </div>
                <div className="text-sm font-medium">{v.title}</div>
                <p className="text-sm whitespace-pre-wrap">{v.text}</p>
              </li>
            ))}
          </ol>
        )}
      </DialogContent>
    </Dialog>
  )
}
