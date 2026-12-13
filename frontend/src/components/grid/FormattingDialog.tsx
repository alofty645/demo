import { useEffect, useState } from 'react'
import { useMutation, useQueryClient } from '@tanstack/react-query'
import { toast } from 'sonner'
import { ArrowDown, ArrowUp, Plus, Trash2 } from 'lucide-react'
import { ApiRequestError, putFormatRules } from '@/api/client'
import type { FieldDefinition, FormatOperator, FormatRule, ItemTypeWithFields } from '@/api/types'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import {
  FORMAT_COLORS,
  OPERATOR_LABELS,
  comparableFields,
  formattableFields,
  operatorsFor,
} from '@/lib/formatRules'
import { cn } from '@/lib/utils'

interface FormattingDialogProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  itemType: ItemTypeWithFields
  rules: FormatRule[]
  /** The table design draft the rules go into */
  design?: string | null
}

const selectClass =
  'h-8 rounded-md border border-input bg-transparent px-2 text-sm focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring'

/**
 * Edit the table's colour rules, like Excel's conditional formatting. Rules
 * are shared: everyone who opens the table sees the same colours. Earlier
 * rules win when two colour the same cell.
 */
export function FormattingDialog({
  open,
  onOpenChange,
  itemType,
  rules,
  design,
}: FormattingDialogProps) {
  const queryClient = useQueryClient()
  const [draft, setDraft] = useState<FormatRule[]>([])
  const [errors, setErrors] = useState<Record<string, string>>({})
  const fields = formattableFields(itemType.fields)

  useEffect(() => {
    if (open) {
      setDraft(rules.map((r) => ({ ...r })))
      setErrors({})
    }
  }, [open, rules])

  const save = useMutation({
    mutationFn: () => putFormatRules(itemType.slug, draft, design),
    onSuccess: (saved) => {
      queryClient.invalidateQueries({ queryKey: ['formatRules', itemType.slug] })
      queryClient.invalidateQueries({ queryKey: ['itemType', itemType.slug] })
      if (design) {
        toast.success('Formatting changed in your draft', {
          description: "It goes live once the table's approvers approve it.",
        })
        onOpenChange(false)
        return
      }
      toast.success(
        saved.rules.length === 0
          ? 'Formatting cleared'
          : `Saved ${saved.rules.length} formatting rule${saved.rules.length === 1 ? '' : 's'}`
      )
      onOpenChange(false)
    },
    onError: (e) => {
      if (e instanceof ApiRequestError && e.details) {
        setErrors(Object.fromEntries(Object.entries(e.details).map(([k, v]) => [k, String(v)])))
      } else toast.error((e as Error).message)
    },
  })

  const update = (i: number, patch: Partial<FormatRule>) =>
    setDraft((d) => d.map((r, j) => (j === i ? { ...r, ...patch } : r)))

  const add = () => {
    const field =
      fields.find((f) => ['number', 'unit_number', 'formula'].includes(f.data_type)) ?? fields[0]
    if (!field) return
    setDraft((d) => [
      ...d,
      {
        field_key: field.key,
        operator: operatorsFor(field)[0],
        value: '',
        compare_to: null,
        color: 'red',
        apply_to: 'cell',
      },
    ])
  }

  const move = (i: number, by: number) =>
    setDraft((d) => {
      const next = [...d]
      const [r] = next.splice(i, 1)
      next.splice(i + by, 0, r)
      return next
    })

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="max-w-3xl">
        <DialogHeader>
          <DialogTitle>Colour cells by rule</DialogTitle>
          <DialogDescription>
            Like Excel's conditional formatting: colour a cell or the whole row when a value meets a
            condition. Everyone sees these colours on {itemType.name}, and Excel export keeps them.
            When two rules colour the same cell, the higher one wins.
          </DialogDescription>
        </DialogHeader>

        <div className="space-y-2 max-h-[60vh] overflow-y-auto py-1">
          {draft.length === 0 && (
            <p className="text-sm text-muted-foreground py-6 text-center">
              No rules yet. For example: Weight kg is more than 20 → red.
            </p>
          )}
          {draft.map((rule, i) => (
            <RuleRow
              key={i}
              rule={rule}
              fields={fields}
              error={errors[String(i)]}
              first={i === 0}
              last={i === draft.length - 1}
              onChange={(patch) => update(i, patch)}
              onMove={(by) => move(i, by)}
              onRemove={() => setDraft((d) => d.filter((_, j) => j !== i))}
            />
          ))}
        </div>
        {errors.rules && <p className="text-sm text-destructive-foreground">{errors.rules}</p>}

        <DialogFooter className="sm:justify-between">
          <Button variant="outline" size="sm" onClick={add} disabled={draft.length >= 30}>
            <Plus className="h-4 w-4 mr-1" />
            Add rule
          </Button>
          <div className="flex gap-2">
            <Button variant="ghost" onClick={() => onOpenChange(false)}>
              Cancel
            </Button>
            <Button onClick={() => save.mutate()} disabled={save.isPending}>
              Save rules
            </Button>
          </div>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}

function RuleRow({
  rule,
  fields,
  error,
  first,
  last,
  onChange,
  onMove,
  onRemove,
}: {
  rule: FormatRule
  fields: FieldDefinition[]
  error?: string
  first: boolean
  last: boolean
  onChange: (patch: Partial<FormatRule>) => void
  onMove: (by: number) => void
  onRemove: () => void
}) {
  const field = fields.find((f) => f.key === rule.field_key)
  const operators = operatorsFor(field)
  const others = comparableFields(field, fields)
  const needsValue = rule.operator !== 'blank' && rule.operator !== 'not_blank'

  return (
    <div
      className={cn('rounded-md border p-2 space-y-1', error && 'border-destructive')}
      data-testid="format-rule"
    >
      <div className="flex flex-wrap items-center gap-2">
        <select
          className={selectClass}
          aria-label="Column"
          value={rule.field_key}
          onChange={(e) => {
            const f = fields.find((x) => x.key === e.target.value)
            const ops = operatorsFor(f)
            onChange({
              field_key: e.target.value,
              operator: ops.includes(rule.operator) ? rule.operator : ops[0],
              compare_to: null,
              value: f?.data_type === 'boolean' ? true : '',
            })
          }}
        >
          {fields.map((f) => (
            <option key={f.key} value={f.key}>
              {f.name}
            </option>
          ))}
        </select>
        <select
          className={selectClass}
          aria-label="Condition"
          value={rule.operator}
          onChange={(e) => onChange({ operator: e.target.value as FormatOperator })}
        >
          {operators.map((op) => (
            <option key={op} value={op}>
              {OPERATOR_LABELS[op]}
            </option>
          ))}
        </select>
        {needsValue && others.length > 0 && (
          <select
            className={selectClass}
            aria-label="Compare with"
            value={rule.compare_to ?? ''}
            onChange={(e) => onChange({ compare_to: e.target.value || null })}
          >
            <option value="">a value</option>
            {others.map((f) => (
              <option key={f.key} value={f.key}>
                {f.name}
              </option>
            ))}
          </select>
        )}
        {needsValue && !rule.compare_to && (
          <ValueInput field={field} value={rule.value} onChange={(value) => onChange({ value })} />
        )}
        <span className="text-xs text-muted-foreground">then colour the</span>
        <select
          className={selectClass}
          aria-label="Apply to"
          value={rule.apply_to}
          onChange={(e) => onChange({ apply_to: e.target.value as 'cell' | 'row' })}
        >
          <option value="cell">cell</option>
          <option value="row">whole row</option>
        </select>
        <div className="flex gap-1" role="radiogroup" aria-label="Colour">
          {FORMAT_COLORS.map((c) => (
            <button
              key={c.key}
              type="button"
              role="radio"
              aria-checked={rule.color === c.key}
              title={c.label}
              onClick={() => onChange({ color: c.key })}
              className={cn(
                'h-5 w-5 rounded-full border-2',
                rule.color === c.key ? 'border-foreground' : 'border-transparent'
              )}
              style={{ background: c.swatch }}
            />
          ))}
        </div>
        <div className="ml-auto flex">
          <Button
            variant="ghost"
            size="icon"
            className="h-7 w-7"
            aria-label="Move up"
            disabled={first}
            onClick={() => onMove(-1)}
          >
            <ArrowUp className="h-3.5 w-3.5" />
          </Button>
          <Button
            variant="ghost"
            size="icon"
            className="h-7 w-7"
            aria-label="Move down"
            disabled={last}
            onClick={() => onMove(1)}
          >
            <ArrowDown className="h-3.5 w-3.5" />
          </Button>
          <Button
            variant="ghost"
            size="icon"
            className="h-7 w-7"
            aria-label="Remove rule"
            onClick={onRemove}
          >
            <Trash2 className="h-3.5 w-3.5" />
          </Button>
        </div>
      </div>
      {error && <p className="text-xs text-destructive-foreground">{error}</p>}
    </div>
  )
}

function ValueInput({
  field,
  value,
  onChange,
}: {
  field: FieldDefinition | undefined
  value: FormatRule['value']
  onChange: (v: FormatRule['value']) => void
}) {
  if (field?.data_type === 'boolean') {
    return (
      <select
        className={selectClass}
        aria-label="Value"
        value={value ? 'true' : 'false'}
        onChange={(e) => onChange(e.target.value === 'true')}
      >
        <option value="true">Yes</option>
        <option value="false">No</option>
      </select>
    )
  }
  if (field?.data_type === 'enum') {
    return (
      <select
        className={selectClass}
        aria-label="Value"
        value={String(value ?? '')}
        onChange={(e) => onChange(e.target.value)}
      >
        <option value="" disabled>
          Pick…
        </option>
        {(field.config.options ?? []).map((o) => (
          <option key={o} value={o}>
            {o}
          </option>
        ))}
      </select>
    )
  }
  return (
    <Input
      aria-label="Value"
      className="h-8 w-32"
      type={field?.data_type === 'date' ? 'date' : 'text'}
      inputMode={
        field && ['number', 'unit_number'].includes(field.data_type) ? 'decimal' : undefined
      }
      value={value == null ? '' : String(value)}
      onChange={(e) => onChange(e.target.value)}
    />
  )
}
