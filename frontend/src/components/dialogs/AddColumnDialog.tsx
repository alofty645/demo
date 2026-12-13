import { useState, useEffect } from 'react'
import { useMutation, useQueryClient, useQuery } from '@tanstack/react-query'
import { toast } from 'sonner'
import { X } from 'lucide-react'
import { createField, createWindchillColumn, updateField, listItemTypes } from '@/api/client'
import type {
  CreateFieldDefinition,
  FieldDefinition,
  FieldWithViolations,
  ItemTypeWithFields,
  FieldConfig,
  WindchillKind,
} from '@/api/types'
import { WindchillMark } from '@/components/windchill/WindchillMark'
import { WINDCHILL_NOUN, WINDCHILL_VALUES, useWindchillStatus } from '@/lib/windchill'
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
import { Badge } from '@/components/ui/badge'

interface AddColumnDialogProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  itemType: ItemTypeWithFields
  /** When set, the dialog edits this column's rules instead of adding a column. */
  field?: FieldDefinition | null
  /** The table design draft the change goes into (it goes live once approved) */
  design?: string | null
}

/** Rule controls shown for each data type. */
const RULES_FOR_TYPE: Record<
  string,
  { unique?: boolean; range?: boolean; pattern?: boolean; multiple?: boolean }
> = {
  text: { unique: true, pattern: true },
  number: { unique: true, range: true },
  unit_number: { range: true },
  record_link: { multiple: true },
  windchill: { multiple: true },
}

function numberOrNull(s: string): number | null {
  if (s.trim() === '') return null
  const n = Number(s)
  return Number.isFinite(n) ? n : null
}

function reportViolations(result: FieldWithViolations) {
  if (result.violations > 0) {
    const n = result.violations
    toast.warning(
      `${n} existing record${n === 1 ? '' : 's'} break${n === 1 ? 's' : ''} this rule. See Data quality.`
    )
  }
}

/** How a lookup column summarises its linked records ('' = list the values). */
const AGGREGATES = [
  { value: '', label: 'Show the values' },
  { value: 'sum', label: 'Total (sum)' },
  { value: 'avg', label: 'Average' },
  { value: 'min', label: 'Lowest' },
  { value: 'max', label: 'Highest' },
  { value: 'count', label: 'Count of records with a value' },
]
const AGGREGATE_PREFIX: Record<string, string> = {
  sum: 'Total',
  avg: 'Average',
  min: 'Lowest',
  max: 'Highest',
  count: 'Count of',
}
const NUMERIC_TYPES = ['number', 'unit_number', 'formula', 'lookup']

const DATA_TYPES = [
  { value: 'text', label: 'Text' },
  { value: 'number', label: 'Number' },
  { value: 'boolean', label: 'Boolean' },
  { value: 'date', label: 'Date' },
  { value: 'enum', label: 'Enum (Options)' },
  { value: 'unit_number', label: 'Unit Number' },
  { value: 'record_link', label: 'Link to Table' },
  { value: 'formula', label: 'Calculated (formula)' },
  { value: 'lookup', label: 'From linked records (lookup or rollup)' },
  { value: 'windchill', label: 'Windchill reference' },
]

export function AddColumnDialog({
  open,
  onOpenChange,
  itemType,
  field,
  design,
}: AddColumnDialogProps) {
  const editing = !!field
  const queryClient = useQueryClient()
  const [name, setName] = useState('')
  const [dataType, setDataType] = useState('text')
  const [isRequired, setIsRequired] = useState(false)
  const [config, setConfig] = useState<FieldConfig>({})
  const [enumOptions, setEnumOptions] = useState<string[]>([])
  const [newOption, setNewOption] = useState('')
  const [unique, setUnique] = useState(false)
  const [min, setMin] = useState('')
  const [max, setMax] = useState('')
  const [pattern, setPattern] = useState('')
  const [patternHint, setPatternHint] = useState('')
  const [allowMultiple, setAllowMultiple] = useState(false)
  const [expression, setExpression] = useState('')
  const [wcKind, setWcKind] = useState<WindchillKind>('part')
  const [wcShow, setWcShow] = useState<string[]>(['wc_revision', 'state'])
  const { data: windchillStatus } = useWindchillStatus()
  const dataTypes = DATA_TYPES.filter((t) => t.value !== 'windchill' || windchillStatus?.enabled)

  const { data: allItemTypes = [] } = useQuery({
    queryKey: ['itemTypes'],
    queryFn: listItemTypes,
  })

  // Reset form when dialog opens/closes
  useEffect(() => {
    if (open) {
      setName(field?.name ?? '')
      setDataType(field?.data_type ?? 'text')
      setIsRequired(field?.is_required ?? false)
      setConfig(field?.config ?? {})
      setEnumOptions(field?.config.options ?? [])
      setNewOption('')
      setUnique(!!field?.config.unique)
      setMin(field?.config.min != null ? String(field.config.min) : '')
      setMax(field?.config.max != null ? String(field.config.max) : '')
      setPattern(field?.config.pattern ?? '')
      setPatternHint(field?.config.pattern_hint ?? '')
      setAllowMultiple(!!field?.config.allow_multiple)
      setExpression('')
      setWcKind('part')
      setWcShow(['wc_revision', 'state'])
    }
  }, [open, field])

  // Auto-populate name when target table is selected for record_link
  useEffect(() => {
    if (!editing && dataType === 'record_link' && config.target_item_type_id) {
      const targetType = allItemTypes.find((t) => t.id === config.target_item_type_id)
      if (targetType) {
        setName(targetType.name)
      }
    }
  }, [editing, dataType, config.target_item_type_id, allItemTypes])

  const mutation = useMutation({
    mutationFn: (data: CreateFieldDefinition) =>
      field
        ? updateField(
            itemType.slug,
            field.id,
            { config: data.config, is_required: data.is_required },
            design
          )
        : createField(itemType.slug, data, design),
    onSuccess: (result) => {
      queryClient.invalidateQueries({ queryKey: ['itemType', itemType.slug] })
      queryClient.invalidateQueries({ queryKey: ['itemTypes'] })
      queryClient.invalidateQueries({ queryKey: ['items', itemType.slug] })
      toast.success(
        design
          ? editing
            ? `Rules for "${name}" changed in your draft`
            : `"${name}" added to your draft`
          : editing
            ? `Updated rules for "${name}"`
            : `Added field "${name}"`,
        design ? { description: "It goes live once the table's approvers approve it." } : undefined
      )
      reportViolations(result)
      onOpenChange(false)
    },
    onError: (error: Error) => {
      toast.error(error.message)
    },
  })

  const windchillMutation = useMutation({
    mutationFn: () =>
      createWindchillColumn(
        itemType.slug,
        {
          name: name.trim(),
          type: wcKind,
          show: wcShow.filter((k) =>
            WINDCHILL_VALUES.find((v) => v.key === k)?.kinds.includes(wcKind)
          ),
          allow_multiple: allowMultiple,
        },
        design
      ),
    onSuccess: (fields) => {
      queryClient.invalidateQueries({ queryKey: ['itemType', itemType.slug] })
      queryClient.invalidateQueries({ queryKey: ['itemTypes'] })
      queryClient.invalidateQueries({ queryKey: ['items', itemType.slug] })
      toast.success(
        fields.length > 1
          ? `Added "${name.trim()}" and ${fields.length - 1} Windchill value column${fields.length === 2 ? '' : 's'}`
          : `Added "${name.trim()}"`
      )
      onOpenChange(false)
    },
    onError: (error: Error) => toast.error(error.message),
  })

  const handleAddOption = () => {
    if (newOption.trim() && !enumOptions.includes(newOption.trim())) {
      setEnumOptions([...enumOptions, newOption.trim()])
      setNewOption('')
    }
  }

  const handleRemoveOption = (opt: string) => {
    setEnumOptions(enumOptions.filter((o) => o !== opt))
  }

  const handleSubmit = () => {
    if (dataType === 'windchill') {
      windchillMutation.mutate()
      return
    }
    const fieldConfig: FieldConfig = {}

    switch (dataType) {
      case 'enum':
        fieldConfig.options = enumOptions
        break
      case 'unit_number':
        fieldConfig.unit = config.unit
        break
      case 'record_link':
        fieldConfig.target_item_type_id = config.target_item_type_id
        fieldConfig.display_field_key = config.display_field_key
        break
      case 'formula':
        fieldConfig.expression = expression.trim()
        if (config.unit?.trim()) fieldConfig.unit = config.unit.trim()
        break
      case 'lookup':
        fieldConfig.link_field_key = config.link_field_key
        fieldConfig.target_field_key = config.target_field_key
        if (config.aggregate) fieldConfig.aggregate = config.aggregate
        break
    }

    // Rules: send every rule the type supports so turning one off clears it
    const rules = RULES_FOR_TYPE[dataType] ?? {}
    if (rules.unique) fieldConfig.unique = unique
    if (rules.range) {
      fieldConfig.min = numberOrNull(min)
      fieldConfig.max = numberOrNull(max)
    }
    if (rules.pattern) {
      fieldConfig.pattern = pattern.trim() || null
      fieldConfig.pattern_hint = patternHint.trim() || null
    }
    if (rules.multiple) fieldConfig.allow_multiple = allowMultiple

    mutation.mutate({
      name,
      data_type: dataType,
      config: fieldConfig,
      is_required: isRequired,
    })
  }

  // Generate key preview
  const keyPreview = name
    .toLowerCase()
    .replace(/[^a-z0-9]/g, '_')
    .replace(/_+/g, '_')
    .replace(/^_|_$/g, '')

  const rules = RULES_FOR_TYPE[dataType] ?? {}
  const minN = numberOrNull(min)
  const maxN = numberOrNull(max)
  const rangeError =
    (min.trim() && minN == null) || (max.trim() && maxN == null)
      ? 'Min and max must be numbers'
      : minN != null && maxN != null && minN > maxN
        ? 'Min cannot be greater than max'
        : null

  const isValid = () => {
    if (!name.trim()) return false
    if (rangeError) return false
    if (editing) return true
    switch (dataType) {
      case 'enum':
        return enumOptions.length > 0
      case 'unit_number':
        return !!config.unit
      case 'record_link':
        return !!config.target_item_type_id && !!config.display_field_key
      case 'windchill':
        return true
      case 'formula':
        return !!expression.trim()
      case 'lookup':
        return !!config.link_field_key && !!config.target_field_key
      default:
        return true
    }
  }

  // Lookups and rollups: a link column here, a column on the table it links to
  const linkColumns = itemType.fields.filter((f) => f.data_type === 'record_link')
  const lookupLink = linkColumns.find((f) => f.key === config.link_field_key)
  const lookupTable = allItemTypes.find((t) => t.id === lookupLink?.config.target_item_type_id)
  const lookupTargets = (lookupTable?.fields ?? []).filter(
    (f) =>
      f.data_type !== 'record_link' &&
      (!config.aggregate || config.aggregate === 'count' || NUMERIC_TYPES.includes(f.data_type))
  )
  const suggestLookupName = (next: FieldConfig) => {
    const link = linkColumns.find((f) => f.key === next.link_field_key)
    const table = allItemTypes.find((t) => t.id === link?.config.target_item_type_id)
    const target = table?.fields.find((f) => f.key === next.target_field_key)
    if (!link || !target) return
    const prefix = next.aggregate ? AGGREGATE_PREFIX[next.aggregate] : ''
    setName(prefix ? `${prefix} ${target.name}` : `${link.name} ${target.name}`)
  }
  const setLookup = (patch: Partial<FieldConfig>) => {
    const next = { ...config, ...patch }
    setConfig(next)
    suggestLookupName(next)
  }

  // Columns a formula can use
  const formulaColumns = itemType.fields.filter((f) =>
    ['number', 'unit_number', 'date'].includes(f.data_type)
  )

  // Get target type fields for record_link display field selection
  const targetType = allItemTypes.find((t) => t.id === config.target_item_type_id)
  const targetFields = targetType?.fields.filter((f) => f.data_type !== 'record_link') || []

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="max-w-md">
        <DialogHeader>
          <DialogTitle>{editing ? `${field?.name} rules` : 'Add Column'}</DialogTitle>
          <DialogDescription>
            {editing
              ? 'Rules apply to every new change. Existing records that break them are counted, not changed.'
              : `Add a new field to ${itemType.name}`}
          </DialogDescription>
        </DialogHeader>

        <div className="space-y-4 py-4">
          {!editing && (
            <>
              <div className="grid gap-2">
                <Label htmlFor="data-type">Data Type</Label>
                <Select
                  value={dataType}
                  onValueChange={(v) => {
                    setDataType(v)
                    if (v === 'windchill' && !name.trim()) setName('Windchill part')
                  }}
                >
                  <SelectTrigger id="data-type">
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    {dataTypes.map((dt) => (
                      <SelectItem key={dt.value} value={dt.value}>
                        {dt.label}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              </div>

              {/* Field name - auto-populated and disabled for record_link */}
              {dataType !== 'record_link' && (
                <div className="grid gap-2">
                  <Label htmlFor="field-name">Field Name</Label>
                  <Input
                    id="field-name"
                    placeholder="e.g., Equipment Name"
                    value={name}
                    onChange={(e) => setName(e.target.value)}
                  />
                  {keyPreview && (
                    <p className="text-xs text-muted-foreground">
                      Key: <code className="bg-muted px-1 rounded">{keyPreview}</code>
                    </p>
                  )}
                </div>
              )}

              {dataType === 'windchill' && (
                <div className="space-y-3">
                  <div className="grid gap-2">
                    <Label>Windchill object</Label>
                    <Select
                      value={wcKind}
                      onValueChange={(v) => {
                        setWcKind(v as WindchillKind)
                        if (!name.trim() || name.startsWith('Windchill '))
                          setName(`Windchill ${WINDCHILL_NOUN[v as WindchillKind]}`)
                      }}
                    >
                      <SelectTrigger>
                        <SelectValue />
                      </SelectTrigger>
                      <SelectContent>
                        <SelectItem value="part">Part</SelectItem>
                        <SelectItem value="document">Document</SelectItem>
                        <SelectItem value="change_notice">Change notice</SelectItem>
                      </SelectContent>
                    </Select>
                  </div>
                  <div className="grid gap-2">
                    <Label>Show beside it, read from Windchill</Label>
                    {WINDCHILL_VALUES.filter((v) => v.kinds.includes(wcKind)).map((v) => (
                      <div key={v.key} className="flex items-center justify-between gap-4">
                        <span className="text-sm">{v.label}</span>
                        <Switch
                          aria-label={`Show ${v.label}`}
                          checked={wcShow.includes(v.key)}
                          onCheckedChange={(on) =>
                            setWcShow(on ? [...wcShow, v.key] : wcShow.filter((k) => k !== v.key))
                          }
                        />
                      </div>
                    ))}
                  </div>
                  <p className="text-xs text-muted-foreground flex items-start gap-1.5">
                    <WindchillMark className="mt-0.5" />
                    <span>
                      Read-only. Windchill stays the master; the sync keeps these values current and
                      flags rows when the revision or state changes.
                    </span>
                  </p>
                </div>
              )}

              {/* Type-specific configuration */}
              {dataType === 'enum' && (
                <div className="grid gap-2">
                  <Label>Options</Label>
                  {enumOptions.length > 0 && (
                    <div className="flex flex-wrap gap-1">
                      {enumOptions.map((opt) => (
                        <Badge key={opt} variant="secondary" className="gap-1">
                          {opt}
                          <button onClick={() => handleRemoveOption(opt)}>
                            <X className="h-3 w-3" />
                          </button>
                        </Badge>
                      ))}
                    </div>
                  )}
                  <div className="flex gap-2">
                    <Input
                      placeholder="Add option"
                      value={newOption}
                      onChange={(e) => setNewOption(e.target.value)}
                      onKeyDown={(e) => e.key === 'Enter' && handleAddOption()}
                    />
                    <Button variant="outline" onClick={handleAddOption}>
                      Add
                    </Button>
                  </div>
                </div>
              )}

              {dataType === 'lookup' && (
                <div className="space-y-3">
                  {linkColumns.length === 0 ? (
                    <p className="text-sm text-muted-foreground">
                      Add a link column first: a lookup reads values through it.
                    </p>
                  ) : (
                    <>
                      <div className="grid gap-2">
                        <Label>Through the link column</Label>
                        <Select
                          value={config.link_field_key ?? ''}
                          onValueChange={(v) =>
                            setLookup({ link_field_key: v, target_field_key: undefined })
                          }
                        >
                          <SelectTrigger aria-label="Link column">
                            <SelectValue placeholder="Pick a link column" />
                          </SelectTrigger>
                          <SelectContent>
                            {linkColumns.map((f) => (
                              <SelectItem key={f.key} value={f.key}>
                                {f.name}
                              </SelectItem>
                            ))}
                          </SelectContent>
                        </Select>
                      </div>
                      <div className="grid gap-2">
                        <Label>Summary</Label>
                        <Select
                          value={config.aggregate ?? 'list'}
                          onValueChange={(v) =>
                            setLookup({
                              aggregate: v === 'list' ? null : (v as FieldConfig['aggregate']),
                              target_field_key: undefined,
                            })
                          }
                        >
                          <SelectTrigger aria-label="Summary">
                            <SelectValue />
                          </SelectTrigger>
                          <SelectContent>
                            {AGGREGATES.map((a) => (
                              <SelectItem key={a.value || 'list'} value={a.value || 'list'}>
                                {a.label}
                              </SelectItem>
                            ))}
                          </SelectContent>
                        </Select>
                      </div>
                      <div className="grid gap-2">
                        <Label>Column on {lookupTable?.name ?? 'the linked table'}</Label>
                        <Select
                          value={config.target_field_key ?? ''}
                          onValueChange={(v) => setLookup({ target_field_key: v })}
                          disabled={!lookupTable}
                        >
                          <SelectTrigger aria-label="Linked column">
                            <SelectValue placeholder="Pick a column" />
                          </SelectTrigger>
                          <SelectContent>
                            {lookupTargets.map((f) => (
                              <SelectItem key={f.key} value={f.key}>
                                {f.name}
                              </SelectItem>
                            ))}
                          </SelectContent>
                        </Select>
                      </div>
                      <p className="text-xs text-muted-foreground">
                        {config.aggregate
                          ? 'A rollup adds up every linked record, e.g. the total weight of an assembly’s parts. It updates whenever a linked record changes.'
                          : 'Shows the linked records’ values here; several links show them separated by commas.'}
                      </p>
                    </>
                  )}
                </div>
              )}

              {dataType === 'formula' && (
                <div className="space-y-2">
                  <Label htmlFor="formula-expression">Formula</Label>
                  <Input
                    id="formula-expression"
                    className="font-mono text-sm"
                    placeholder="e.g., [Unit Cost] * [Quantity]"
                    value={expression}
                    onChange={(e) => setExpression(e.target.value)}
                  />
                  {formulaColumns.length > 0 && (
                    <div className="flex flex-wrap gap-1" aria-label="Insert a column">
                      {formulaColumns.map((f) => (
                        <button
                          key={f.id}
                          type="button"
                          className="text-xs rounded border px-1.5 py-0.5 hover:bg-accent"
                          onClick={() =>
                            setExpression(
                              (e) => `${e}${e && !e.endsWith(' ') ? ' ' : ''}[${f.name}]`
                            )
                          }
                        >
                          {f.name}
                        </button>
                      ))}
                    </div>
                  )}
                  <p className="text-xs text-muted-foreground">
                    Use + − * / and brackets over number and date columns, and round(x, 1), abs,
                    min, max, today(). Date minus date gives days. Worked out on every read, so it
                    is never out of date and can't be edited by hand.
                  </p>
                  <div className="grid gap-2 pt-1">
                    <Label htmlFor="formula-unit">Unit (optional)</Label>
                    <Input
                      id="formula-unit"
                      placeholder="e.g., days, kg, £"
                      value={config.unit ?? ''}
                      onChange={(e) => setConfig({ ...config, unit: e.target.value })}
                    />
                  </div>
                </div>
              )}

              {dataType === 'unit_number' && (
                <div className="grid gap-2">
                  <Label htmlFor="unit">Unit</Label>
                  <Input
                    id="unit"
                    placeholder="e.g., tonnes, kg, metres"
                    value={config.unit || ''}
                    onChange={(e) => setConfig({ ...config, unit: e.target.value })}
                  />
                </div>
              )}

              {dataType === 'record_link' && (
                <div className="space-y-4">
                  <div className="grid gap-2">
                    <Label>Link to Table</Label>
                    <Select
                      value={config.target_item_type_id || ''}
                      onValueChange={(v) =>
                        setConfig({
                          ...config,
                          target_item_type_id: v,
                          display_field_key: undefined,
                        })
                      }
                    >
                      <SelectTrigger>
                        <SelectValue placeholder="Select table..." />
                      </SelectTrigger>
                      <SelectContent>
                        {allItemTypes.map((t) => (
                          <SelectItem key={t.id} value={t.id}>
                            {t.name}
                          </SelectItem>
                        ))}
                      </SelectContent>
                    </Select>
                  </div>

                  {config.target_item_type_id && targetFields.length > 0 && (
                    <div className="grid gap-2">
                      <Label>Display Field</Label>
                      <Select
                        value={config.display_field_key || ''}
                        onValueChange={(v) => setConfig({ ...config, display_field_key: v })}
                      >
                        <SelectTrigger>
                          <SelectValue placeholder="Select field to display..." />
                        </SelectTrigger>
                        <SelectContent>
                          {targetFields.map((f) => (
                            <SelectItem key={f.key} value={f.key}>
                              {f.name}
                            </SelectItem>
                          ))}
                        </SelectContent>
                      </Select>
                    </div>
                  )}

                  {/* Show auto-populated field name (greyed out) */}
                  {config.target_item_type_id && (
                    <div className="grid gap-2">
                      <Label htmlFor="field-name-link">Field Name</Label>
                      <Input
                        id="field-name-link"
                        value={name}
                        disabled
                        className="bg-muted text-muted-foreground"
                      />
                      {keyPreview && (
                        <p className="text-xs text-muted-foreground">
                          Key: <code className="bg-muted px-1 rounded">{keyPreview}</code>
                        </p>
                      )}
                    </div>
                  )}
                </div>
              )}
            </>
          )}

          {/* Column rules */}
          {(rules.unique || rules.range || rules.pattern || rules.multiple) && (
            <div className="space-y-3 rounded-md border p-3">
              <p className="text-sm font-medium">Rules</p>
              {rules.unique && (
                <div className="flex items-center justify-between gap-4">
                  <div>
                    <Label htmlFor="rule-unique">Unique</Label>
                    <p className="text-xs text-muted-foreground">
                      No two records may share a value
                    </p>
                  </div>
                  <Switch id="rule-unique" checked={unique} onCheckedChange={setUnique} />
                </div>
              )}
              {rules.range && (
                <div className="grid gap-2">
                  <div className="grid grid-cols-2 gap-2">
                    <div className="grid gap-1">
                      <Label htmlFor="rule-min">Min</Label>
                      <Input
                        id="rule-min"
                        inputMode="decimal"
                        placeholder="No minimum"
                        value={min}
                        onChange={(e) => setMin(e.target.value)}
                      />
                    </div>
                    <div className="grid gap-1">
                      <Label htmlFor="rule-max">Max</Label>
                      <Input
                        id="rule-max"
                        inputMode="decimal"
                        placeholder="No maximum"
                        value={max}
                        onChange={(e) => setMax(e.target.value)}
                      />
                    </div>
                  </div>
                  {rangeError && <p className="text-xs text-destructive">{rangeError}</p>}
                </div>
              )}
              {rules.pattern && (
                <div className="grid gap-2">
                  <div className="grid gap-1">
                    <Label htmlFor="rule-pattern">Pattern</Label>
                    <Input
                      id="rule-pattern"
                      className="font-mono"
                      placeholder="e.g. BRK-\d{4}"
                      value={pattern}
                      onChange={(e) => setPattern(e.target.value)}
                    />
                    <p className="text-xs text-muted-foreground">
                      A regular expression the whole value must match
                    </p>
                  </div>
                  {pattern.trim() && (
                    <div className="grid gap-1">
                      <Label htmlFor="rule-hint">Hint shown to users</Label>
                      <Input
                        id="rule-hint"
                        placeholder="e.g. Use BRK- and four digits"
                        value={patternHint}
                        onChange={(e) => setPatternHint(e.target.value)}
                      />
                    </div>
                  )}
                </div>
              )}
              {rules.multiple && (
                <div className="flex items-center justify-between gap-4">
                  <div>
                    <Label htmlFor="rule-multiple">Allow multiple</Label>
                    <p className="text-xs text-muted-foreground">
                      Link each record to several, e.g. approved suppliers
                    </p>
                  </div>
                  <Switch
                    id="rule-multiple"
                    checked={allowMultiple}
                    onCheckedChange={setAllowMultiple}
                  />
                </div>
              )}
            </div>
          )}

          {!['record_link', 'windchill', 'formula', 'lookup'].includes(dataType) && (
            <div className="flex items-center justify-between">
              <Label htmlFor="required">Required</Label>
              <Switch id="required" checked={isRequired} onCheckedChange={setIsRequired} />
            </div>
          )}
        </div>

        <DialogFooter>
          <Button variant="outline" onClick={() => onOpenChange(false)}>
            Cancel
          </Button>
          <Button
            onClick={handleSubmit}
            disabled={!isValid() || mutation.isPending || windchillMutation.isPending}
          >
            {mutation.isPending || windchillMutation.isPending
              ? 'Saving...'
              : editing
                ? 'Save rules'
                : 'Add Column'}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
