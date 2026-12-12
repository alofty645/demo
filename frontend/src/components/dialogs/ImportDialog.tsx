import { useMemo, useRef, useState } from 'react'
import { useQueryClient } from '@tanstack/react-query'
import { useNavigate } from 'react-router-dom'
import { toast } from 'sonner'
import { AlertTriangle, CheckCircle2, Copy, Download, FileSpreadsheet, Upload } from 'lucide-react'
import {
  ApiRequestError,
  createItemType,
  downloadProblemRows,
  previewImport,
  runImport,
} from '@/api/client'
import type {
  CreateFieldDefinition,
  GuessedType,
  ImportOptions,
  ImportPreview,
  ImportResult,
  ImportRowResult,
  ItemTypeWithFields,
} from '@/api/types'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Switch } from '@/components/ui/switch'
import { ScrollArea } from '@/components/ui/scroll-area'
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
import { firstDetail } from '@/lib/links'
import { cn } from '@/lib/utils'

const IGNORE = '__ignore__'
const TYPE_LABELS: Record<GuessedType, string> = {
  text: 'Text',
  number: 'Number',
  boolean: 'Yes / No',
  enum: 'Choice list',
  date: 'Date',
}

type Step = 'upload' | 'map' | 'check'
type ProblemFilter = 'all' | 'error' | 'duplicate'

interface ImportDialogProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  /** The table to import into; null creates a new table from the file. */
  itemType: ItemTypeWithFields | null
}

const norm = (s: string) => s.toLowerCase().replace(/[^a-z0-9]/g, '')

/** The column most likely to hold each record's ID. */
function guessIdColumn(headers: string[]): string | null {
  const exact = ['id', 'partnumber', 'partno', 'pn', 'code', 'number', 'itemcode']
  return (
    headers.find((h) => exact.includes(norm(h))) ??
    headers.find((h) => /(number|no|id|code)$/.test(norm(h))) ??
    headers[0] ??
    null
  )
}

function formatCell(v: unknown): string {
  if (v === null || v === undefined) return ''
  if (typeof v === 'boolean') return v ? 'Yes' : 'No'
  return String(v)
}

/** Upload → map columns → check (dry run) → import. */
export function ImportDialog({ open, onOpenChange, itemType }: ImportDialogProps) {
  const queryClient = useQueryClient()
  const navigate = useNavigate()
  const fileInput = useRef<HTMLInputElement>(null)

  const [step, setStep] = useState<Step>('upload')
  const [file, setFile] = useState<File | null>(null)
  const [preview, setPreview] = useState<ImportPreview | null>(null)
  // The table being imported into: given, or created from the file at the check step
  const [table, setTable] = useState<ItemTypeWithFields | null>(itemType)
  const [tableName, setTableName] = useState('')
  // header → field key (existing table) or column type (new table), or IGNORE
  const [mapping, setMapping] = useState<Record<string, string>>({})
  const [idColumn, setIdColumn] = useState<string | null>(null)
  const [updateExisting, setUpdateExisting] = useState(false)
  const [result, setResult] = useState<ImportResult | null>(null)
  const [problemFilter, setProblemFilter] = useState<ProblemFilter>('all')
  const [busy, setBusy] = useState(false)
  const [dragOver, setDragOver] = useState(false)

  const creatingTable = !table
  const editableFields = useMemo(
    () =>
      (table?.fields ?? []).filter((f) => f.data_type !== 'lookup' && f.data_type !== 'formula'),
    [table]
  )

  const reset = () => {
    setStep('upload')
    setFile(null)
    setPreview(null)
    setTable(itemType)
    setTableName('')
    setMapping({})
    setIdColumn(null)
    setUpdateExisting(false)
    setResult(null)
    setProblemFilter('all')
    setBusy(false)
  }

  const close = (next: boolean) => {
    if (!next) reset()
    onOpenChange(next)
  }

  const showError = (error: unknown) => {
    const detail = error instanceof ApiRequestError ? firstDetail(error.details) : null
    toast.error(detail ?? (error as Error).message)
  }

  /** Map each header onto the given table's columns by name. */
  const autoMap = (headers: string[], target: ItemTypeWithFields, id: string | null) => {
    const next: Record<string, string> = {}
    for (const h of headers) {
      const field = target.fields.find(
        (f) =>
          f.data_type !== 'lookup' &&
          f.data_type !== 'formula' &&
          (norm(f.name) === norm(h) || norm(f.key) === norm(h))
      )
      next[h] = field && h !== id ? field.key : IGNORE
    }
    return next
  }

  const chooseFile = async (f: File) => {
    setBusy(true)
    try {
      const p = await previewImport(f)
      setFile(f)
      setPreview(p)
      const id = guessIdColumn(p.headers)
      setIdColumn(id)
      if (itemType) {
        setMapping(autoMap(p.headers, itemType, itemType.id_mode === 'user' ? id : null))
      } else {
        setTableName(f.name.replace(/\.[^.]+$/, '').replace(/[-_]+/g, ' '))
        const next: Record<string, string> = {}
        for (const h of p.headers) next[h] = h === id ? IGNORE : (p.guessed_types[h] ?? 'text')
        setMapping(next)
      }
      setStep('map')
    } catch (error) {
      showError(error)
    } finally {
      setBusy(false)
    }
  }

  const options = (target: ItemTypeWithFields, map: Record<string, string>): ImportOptions => ({
    id_column: idColumn,
    mapping: Object.fromEntries(
      Object.entries(map).map(([h, key]) => [
        h,
        key === IGNORE || !target.fields.some((f) => f.key === key) ? null : key,
      ])
    ),
    update_existing: updateExisting,
  })

  /** New-table mode: create the table with one column per mapped header. */
  const createTableFromFile = async (): Promise<[ItemTypeWithFields, Record<string, string>]> => {
    const fields: CreateFieldDefinition[] = []
    for (const h of preview!.headers) {
      const type = mapping[h]
      if (!type || type === IGNORE || h === idColumn) continue
      fields.push({
        name: h,
        data_type: type as CreateFieldDefinition['data_type'],
        config: type === 'enum' ? { options: preview!.enum_options[h] ?? [] } : {},
      })
    }
    const created = await createItemType({
      name: tableName.trim(),
      id_mode: 'user',
      icon: 'file-spreadsheet',
      fields,
    })
    queryClient.invalidateQueries({ queryKey: ['itemTypes'] })
    const map: Record<string, string> = {}
    for (const h of preview!.headers) {
      const field = created.fields.find((f) => f.name === h)
      map[h] = field && h !== idColumn ? field.key : IGNORE
    }
    return [created, map]
  }

  const check = async () => {
    if (!file) return
    setBusy(true)
    try {
      let target = table
      let map = mapping
      if (!target) {
        ;[target, map] = await createTableFromFile()
        setTable(target)
        setMapping(map)
      }
      setResult(await runImport(target.slug, file, options(target, map), true))
      setStep('check')
    } catch (error) {
      showError(error)
    } finally {
      setBusy(false)
    }
  }

  const commit = async () => {
    if (!file || !table) return
    setBusy(true)
    try {
      const done = await runImport(table.slug, file, options(table, mapping), false)
      const { ok, updated } = done.summary
      queryClient.invalidateQueries({ queryKey: ['items', table.slug] })
      queryClient.invalidateQueries({ queryKey: ['itemTypes'] })
      queryClient.invalidateQueries({ queryKey: ['quality'] })
      queryClient.invalidateQueries({ queryKey: ['activity'] })
      const parts = [`${ok.toLocaleString()} added`]
      if (updated) parts.push(`${updated.toLocaleString()} updated`)
      toast.success(`Imported into ${table.name}: ${parts.join(', ')}`, {
        action: {
          label: 'View in Activity',
          onClick: () => navigate(`/activity?batch=${done.batch_id}`),
        },
        duration: 10_000,
      })
      const slug = table.slug
      close(false)
      navigate(`/t/${slug}`)
    } catch (error) {
      showError(error)
      setBusy(false)
    }
  }

  const downloadProblems = async () => {
    if (!file || !table) return
    try {
      await downloadProblemRows(table.slug, file, options(table, mapping))
    } catch (error) {
      showError(error)
    }
  }

  const fieldName = (key: string) =>
    key === 'item_code'
      ? (idColumn ?? 'ID')
      : (table?.fields.find((f) => f.key === key)?.name ?? key)

  const problems = (result?.rows ?? []).filter(
    (r) =>
      (r.status === 'error' || r.status === 'duplicate') &&
      (problemFilter === 'all' || r.status === problemFilter)
  )
  const ready = (result?.summary.ok ?? 0) + (result?.summary.updated ?? 0)
  const needsId = creatingTable || table?.id_mode === 'user'
  const mappedCount = Object.entries(mapping).filter(
    ([h, v]) => v !== IGNORE && h !== idColumn
  ).length
  const canCheck =
    !!file &&
    (!needsId || !!idColumn) &&
    (!creatingTable || tableName.trim().length > 0) &&
    mappedCount > 0

  const title =
    creatingTable && step !== 'check'
      ? 'New table from spreadsheet'
      : `Import into ${table?.name ?? ''}`

  return (
    <Dialog open={open} onOpenChange={close}>
      <DialogContent className="max-w-3xl max-h-[90vh] flex flex-col">
        <DialogHeader>
          <DialogTitle className="flex items-center gap-2">
            <FileSpreadsheet className="h-5 w-5" />
            {title}
          </DialogTitle>
          <DialogDescription>
            <StepIndicator step={step} />
          </DialogDescription>
        </DialogHeader>

        {step === 'upload' && (
          <div
            className={cn(
              'border-2 border-dashed rounded-lg p-10 text-center space-y-3 transition-colors',
              dragOver && 'border-primary bg-primary/5'
            )}
            onDragOver={(e) => {
              e.preventDefault()
              setDragOver(true)
            }}
            onDragLeave={() => setDragOver(false)}
            onDrop={(e) => {
              e.preventDefault()
              setDragOver(false)
              const f = e.dataTransfer.files[0]
              if (f) chooseFile(f)
            }}
          >
            <Upload className="h-8 w-8 mx-auto text-muted-foreground" />
            <p className="text-sm">Drop an Excel (.xlsx) or CSV file here</p>
            <p className="text-xs text-muted-foreground">
              First sheet only. Up to 10 MB and 20,000 rows. Nothing is saved until you confirm.
            </p>
            <input
              ref={fileInput}
              type="file"
              accept=".xlsx,.xlsm,.xls,.csv"
              className="hidden"
              aria-label="Spreadsheet file"
              onChange={(e) => {
                const f = e.target.files?.[0]
                if (f) chooseFile(f)
                e.target.value = ''
              }}
            />
            <Button onClick={() => fileInput.current?.click()} disabled={busy}>
              {busy ? 'Reading…' : 'Choose file'}
            </Button>
          </div>
        )}

        {step === 'map' && preview && (
          <div className="flex-1 min-h-0 flex flex-col gap-4">
            <p className="text-sm text-muted-foreground">
              <span className="font-medium text-foreground">{file?.name}</span> has{' '}
              {preview.row_count.toLocaleString()} rows and {preview.headers.length} columns.
            </p>

            <div className="grid grid-cols-2 gap-4">
              {creatingTable && (
                <div className="space-y-1">
                  <Label htmlFor="import-table-name">Table name</Label>
                  <Input
                    id="import-table-name"
                    value={tableName}
                    onChange={(e) => setTableName(e.target.value)}
                  />
                </div>
              )}
              <div className="space-y-1">
                <Label>Column with each record's ID</Label>
                <Select
                  value={idColumn ?? IGNORE}
                  onValueChange={(v) => {
                    const id = v === IGNORE ? null : v
                    setIdColumn(id)
                    if (id) setMapping((m) => ({ ...m, [id]: IGNORE }))
                  }}
                >
                  <SelectTrigger aria-label="ID column">
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    {!needsId && (
                      <SelectItem value={IGNORE}>None (number them automatically)</SelectItem>
                    )}
                    {preview.headers.map((h) => (
                      <SelectItem key={h} value={h}>
                        {h}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              </div>
              {!creatingTable && (
                <div className="flex items-center gap-2 pt-6">
                  <Switch
                    id="update-existing"
                    checked={updateExisting}
                    onCheckedChange={setUpdateExisting}
                  />
                  <Label htmlFor="update-existing" className="font-normal">
                    Update records whose ID already exists
                  </Label>
                </div>
              )}
            </div>

            <ScrollArea className="flex-1 min-h-0 border rounded-md">
              <table className="w-full text-sm">
                <thead className="sticky top-0 bg-card">
                  <tr className="text-left text-xs text-muted-foreground">
                    <th className="p-2 font-medium">Spreadsheet column</th>
                    <th className="p-2 font-medium">Sample values</th>
                    <th className="p-2 font-medium w-56">
                      {creatingTable ? 'New column type' : 'Goes into'}
                    </th>
                  </tr>
                </thead>
                <tbody>
                  {preview.headers.map((h, col) => {
                    const samples = preview.sample_rows
                      .map((r) => formatCell(r[col]))
                      .filter(Boolean)
                      .slice(0, 3)
                    const isId = h === idColumn
                    return (
                      <tr key={h} className="border-t">
                        <td className="p-2 font-medium">{h}</td>
                        <td className="p-2 text-muted-foreground truncate max-w-xs">
                          {samples.join(' · ') || '—'}
                        </td>
                        <td className="p-2">
                          {isId ? (
                            <span className="text-xs text-muted-foreground">Record ID</span>
                          ) : (
                            <Select
                              value={mapping[h] ?? IGNORE}
                              onValueChange={(v) => setMapping((m) => ({ ...m, [h]: v }))}
                            >
                              <SelectTrigger className="h-8" aria-label={`${h} goes into`}>
                                <SelectValue />
                              </SelectTrigger>
                              <SelectContent>
                                <SelectItem value={IGNORE}>Ignore</SelectItem>
                                {creatingTable
                                  ? (Object.keys(TYPE_LABELS) as GuessedType[]).map((t) => (
                                      <SelectItem key={t} value={t}>
                                        {TYPE_LABELS[t]}
                                        {preview.guessed_types[h] === t ? ' (guessed)' : ''}
                                      </SelectItem>
                                    ))
                                  : editableFields.map((f) => (
                                      <SelectItem key={f.key} value={f.key}>
                                        {f.name}
                                        {f.data_type === 'record_link' ? ' (link)' : ''}
                                      </SelectItem>
                                    ))}
                              </SelectContent>
                            </Select>
                          )}
                        </td>
                      </tr>
                    )
                  })}
                </tbody>
              </table>
            </ScrollArea>
            {!creatingTable && editableFields.some((f) => f.data_type === 'record_link') && (
              <p className="text-xs text-muted-foreground">
                Link columns match the other table's ID or name, ignoring case. Separate several
                with commas. Unknown names are flagged, never created.
              </p>
            )}
          </div>
        )}

        {step === 'check' && result && (
          <div className="flex-1 min-h-0 flex flex-col gap-4">
            <div className="grid grid-cols-3 gap-3">
              <SummaryCard
                icon={<CheckCircle2 className="h-5 w-5 text-success" />}
                value={ready}
                label={
                  result.summary.updated
                    ? `ready (${result.summary.updated} updates)`
                    : 'ready to import'
                }
              />
              <SummaryCard
                icon={<AlertTriangle className="h-5 w-5 text-destructive" />}
                value={result.summary.error}
                label="problems"
                active={problemFilter === 'error'}
                onClick={() => setProblemFilter(problemFilter === 'error' ? 'all' : 'error')}
              />
              <SummaryCard
                icon={<Copy className="h-5 w-5 text-warning" />}
                value={result.summary.duplicate}
                label="already exist"
                active={problemFilter === 'duplicate'}
                onClick={() =>
                  setProblemFilter(problemFilter === 'duplicate' ? 'all' : 'duplicate')
                }
              />
            </div>

            {result.summary.error + result.summary.duplicate > 0 ? (
              <>
                <div className="flex items-center justify-between">
                  <p className="text-sm text-muted-foreground">
                    These rows will be skipped. Fix them in the spreadsheet and import it again.
                  </p>
                  <Button variant="outline" size="sm" onClick={downloadProblems}>
                    <Download className="h-4 w-4 mr-1" />
                    Download problem rows
                  </Button>
                </div>
                <ScrollArea className="flex-1 min-h-0 border rounded-md">
                  <ul className="divide-y text-sm">
                    {problems.map((row) => (
                      <ProblemRow key={row.row_number} row={row} fieldName={fieldName} />
                    ))}
                  </ul>
                </ScrollArea>
              </>
            ) : (
              <p className="text-sm text-muted-foreground">Every row passed the table's rules.</p>
            )}
          </div>
        )}

        <DialogFooter>
          {step === 'map' && (
            <>
              <Button variant="ghost" onClick={() => setStep('upload')}>
                Back
              </Button>
              <Button onClick={check} disabled={!canCheck || busy}>
                {busy ? 'Checking…' : creatingTable ? 'Create table and check' : 'Check rows'}
              </Button>
            </>
          )}
          {step === 'check' && (
            <>
              <Button variant="ghost" onClick={() => setStep('map')} disabled={busy}>
                Back
              </Button>
              <Button onClick={commit} disabled={ready === 0 || busy}>
                {busy ? 'Importing…' : `Import ${ready.toLocaleString()} records`}
              </Button>
            </>
          )}
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}

function StepIndicator({ step }: { step: Step }) {
  const steps: [Step, string][] = [
    ['upload', 'Upload'],
    ['map', 'Map columns'],
    ['check', 'Check and import'],
  ]
  const current = steps.findIndex(([s]) => s === step)
  return (
    <span className="flex gap-2 text-xs">
      {steps.map(([s, label], i) => (
        <span
          key={s}
          className={cn(i === current ? 'text-foreground font-medium' : 'text-muted-foreground')}
        >
          {i + 1}. {label}
          {i < steps.length - 1 && <span className="ml-2 text-muted-foreground">›</span>}
        </span>
      ))}
    </span>
  )
}

function SummaryCard({
  icon,
  value,
  label,
  active,
  onClick,
}: {
  icon: React.ReactNode
  value: number
  label: string
  active?: boolean
  onClick?: () => void
}) {
  return (
    <button
      type="button"
      onClick={onClick}
      disabled={!onClick}
      className={cn(
        'border rounded-lg p-3 text-left flex items-center gap-3 transition-colors',
        onClick && 'hover:bg-accent/50',
        active && 'ring-2 ring-primary'
      )}
    >
      {icon}
      <div>
        <div className="text-2xl font-semibold tabular-nums">{value.toLocaleString()}</div>
        <div className="text-xs text-muted-foreground">{label}</div>
      </div>
    </button>
  )
}

function ProblemRow({
  row,
  fieldName,
}: {
  row: ImportRowResult
  fieldName: (key: string) => string
}) {
  return (
    <li className="p-2 flex gap-3">
      <span className="text-xs text-muted-foreground w-14 shrink-0 pt-0.5">
        Row {row.row_number}
      </span>
      <span className="font-mono w-28 shrink-0 truncate">{row.item_code ?? '—'}</span>
      <span className="flex-1 space-y-0.5">
        {Object.entries(row.errors).map(([key, msg]) => (
          <span key={key} className="block">
            <span className="font-medium">{fieldName(key)}:</span>{' '}
            <span className={row.status === 'duplicate' ? 'text-warning' : 'text-red-400'}>
              {msg}
            </span>
          </span>
        ))}
      </span>
    </li>
  )
}
