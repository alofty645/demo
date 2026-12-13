/** Field editors and link cards for the record inspector. */
import { useState, useId } from 'react'
import { useQuery } from '@tanstack/react-query'
import { AlertTriangle, Link as LinkIcon } from 'lucide-react'
import { getItem, listItemTypes } from '@/api/client'
import type { FieldDefinition, HydratedLink } from '@/api/types'
import { LinkPicker } from '@/components/grid/LinkPicker'
import { linkList, pickedFromLink, type PickedRecord } from '@/lib/links'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Badge } from '@/components/ui/badge'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { Switch } from '@/components/ui/switch'
import { cn, stringToColor } from '@/lib/utils'

export function FieldEditor({
  readOnly,
  item,
  pendingChanges,
  pendingPicked,
  onFieldChange,
  onLinkChange,
}: {
  readOnly: boolean
  item: NonNullable<Awaited<ReturnType<typeof getItem>>>
  pendingChanges: Record<string, unknown>
  pendingPicked: Record<string, PickedRecord[]>
  onFieldChange: (key: string, value: unknown) => void
  onLinkChange: (key: string, picked: PickedRecord[], multiple: boolean) => void
}) {
  const { data: itemTypes } = useQuery({ queryKey: ['itemTypes'], queryFn: listItemTypes })
  const itemType = itemTypes?.find((t) => t.slug === item.item_type.slug)
  const fields = itemType?.fields || []

  return (
    <div className="space-y-4">
      {fields.map((field) => (
        <FieldInput
          key={field.key}
          field={field}
          disabled={readOnly}
          value={pendingChanges[field.key] ?? item.properties[field.key]}
          links={linkList(item.links[field.key])}
          pendingPicked={pendingPicked[field.key]}
          onChange={(v) => onFieldChange(field.key, v)}
          onLinkChange={(picked) => onLinkChange(field.key, picked, !!field.config.allow_multiple)}
        />
      ))}
    </div>
  )
}

function FieldInput({
  field,
  disabled,
  value,
  links,
  pendingPicked,
  onChange,
  onLinkChange,
}: {
  field: FieldDefinition
  disabled: boolean
  value: unknown
  links: HydratedLink[]
  pendingPicked?: PickedRecord[]
  onChange: (value: unknown) => void
  onLinkChange: (picked: PickedRecord[]) => void
}) {
  const [pickerOpen, setPickerOpen] = useState(false)
  const inputId = useId()
  const { data: itemTypes } = useQuery({ queryKey: ['itemTypes'], queryFn: listItemTypes })
  const targetType = itemTypes?.find((t) => t.id === field.config.target_item_type_id)

  switch (field.data_type) {
    case 'text':
      return (
        <div className="grid gap-2">
          <Label htmlFor={inputId}>{field.name}</Label>
          <Input
            id={inputId}
            disabled={disabled}
            value={(value as string) || ''}
            onChange={(e) => onChange(e.target.value || null)}
          />
        </div>
      )

    case 'number':
      return (
        <div className="grid gap-2">
          <Label htmlFor={inputId}>{field.name}</Label>
          <Input
            id={inputId}
            type="number"
            disabled={disabled}
            value={value != null ? String(value) : ''}
            onChange={(e) => onChange(e.target.value ? Number(e.target.value) : null)}
          />
        </div>
      )

    case 'date':
      return (
        <div className="grid gap-2">
          <Label htmlFor={inputId}>{field.name}</Label>
          <Input
            id={inputId}
            type="date"
            disabled={disabled}
            value={(value as string) ?? ''}
            onChange={(e) => onChange(e.target.value || null)}
          />
        </div>
      )

    case 'boolean':
      return (
        <div className="flex items-center justify-between">
          <Label htmlFor={inputId}>{field.name}</Label>
          <Switch
            id={inputId}
            disabled={disabled}
            checked={!!value}
            onCheckedChange={(v) => onChange(v)}
          />
        </div>
      )

    case 'enum':
      return (
        <div className="grid gap-2">
          <Label htmlFor={inputId}>{field.name}</Label>
          <Select
            disabled={disabled}
            value={(value as string) || ''}
            onValueChange={(v) => onChange(v || null)}
          >
            <SelectTrigger id={inputId}>
              <SelectValue placeholder="Select..." />
            </SelectTrigger>
            <SelectContent>
              {field.config.options?.map((opt) => (
                <SelectItem key={opt} value={opt}>
                  <Badge style={{ backgroundColor: stringToColor(opt), color: '#fff' }}>
                    {opt}
                  </Badge>
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>
      )

    case 'unit_number': {
      const unitVal = value as { value?: number; unit?: string } | number | null
      const numValue = typeof unitVal === 'object' ? unitVal?.value : unitVal
      return (
        <div className="grid gap-2">
          <Label htmlFor={inputId}>{field.name}</Label>
          <div className="flex gap-2">
            <Input
              id={inputId}
              type="number"
              disabled={disabled}
              value={numValue != null ? String(numValue) : ''}
              onChange={(e) =>
                onChange(
                  e.target.value ? { value: Number(e.target.value), unit: field.config.unit } : null
                )
              }
              className="flex-1"
            />
            <span className="flex items-center px-3 bg-muted rounded-md text-sm text-muted-foreground">
              {field.config.unit}
            </span>
          </div>
        </div>
      )
    }

    case 'record_link': {
      const multiple = !!field.config.allow_multiple
      const picked = pendingPicked ?? links.map(pickedFromLink)
      const suspect = links.some((l) => l.is_suspect)
      return (
        <div className="grid gap-2">
          <Label className="flex items-center gap-2">
            <LinkIcon className="h-3 w-3 text-muted-foreground" />
            {field.name}
            <span className="text-xs text-muted-foreground">
              (Link to {multiple ? 'several ' : ''}
              {targetType?.name})
            </span>
            {suspect && (
              <Badge variant="warning" className="text-xs">
                <AlertTriangle className="h-3 w-3 mr-1" />
                Suspect
              </Badge>
            )}
          </Label>
          {!pickerOpen && (
            <div className="flex items-center gap-2">
              <div className="flex flex-1 flex-wrap gap-1 min-h-9 items-center rounded-md border px-2 py-1">
                {picked.length === 0 && <span className="text-sm text-muted-foreground">None</span>}
                {picked.map((p) => (
                  <span
                    key={p.id}
                    className="inline-flex items-center gap-1 rounded bg-secondary px-2 py-0.5 text-xs"
                  >
                    <span className="font-mono">{p.item_code}</span>
                    <span className="text-muted-foreground truncate max-w-[160px]">{p.label}</span>
                  </span>
                ))}
              </div>
              {!disabled && targetType && (
                <Button variant="outline" size="sm" onClick={() => setPickerOpen(true)}>
                  {picked.length === 0 ? 'Choose' : multiple ? 'Edit' : 'Change'}
                </Button>
              )}
            </div>
          )}
          {pickerOpen && targetType && (
            <div className="grid gap-2">
              <LinkPicker
                targetSlug={targetType.slug}
                targetName={targetType.name}
                multiple={multiple}
                selected={picked}
                autoFocus
                onChange={(next) => {
                  onLinkChange(next)
                  if (!multiple) setPickerOpen(false)
                }}
              />
              {multiple && (
                <Button
                  variant="outline"
                  size="sm"
                  className="justify-self-end"
                  onClick={() => setPickerOpen(false)}
                >
                  Done
                </Button>
              )}
            </div>
          )}
        </div>
      )
    }

    default:
      return null
  }
}

export function LinkCard({ link, onClick }: { link: HydratedLink; onClick: () => void }) {
  return (
    <button
      className={cn(
        'w-full p-2 rounded-md text-left text-sm hover:bg-accent',
        link.is_suspect && 'ring-1 ring-warning'
      )}
      onClick={onClick}
    >
      <div className="flex items-center gap-2">
        {link.is_suspect && <AlertTriangle className="h-3 w-3 text-warning" />}
        <span className="font-mono">{link.target_item_code}</span>
        <Badge variant="outline" className="text-xs">
          {link.target_revision}
        </Badge>
        <span className="text-muted-foreground truncate">{link.target_label}</span>
      </div>
      {link.pinned_target_revision && (
        <p className="text-xs text-muted-foreground mt-1">
          Pinned to Rev {link.pinned_target_revision}
        </p>
      )}
    </button>
  )
}
