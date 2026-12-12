import { useState, useEffect } from 'react'
import { useMutation, useQueryClient, useQuery } from '@tanstack/react-query'
import { toast } from 'sonner'
import { X } from 'lucide-react'
import { createField, listItemTypes } from '@/api/client'
import type { CreateFieldDefinition, ItemTypeWithFields, FieldConfig } from '@/api/types'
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
}

const DATA_TYPES = [
  { value: 'text', label: 'Text' },
  { value: 'number', label: 'Number' },
  { value: 'boolean', label: 'Boolean' },
  { value: 'enum', label: 'Enum (Options)' },
  { value: 'unit_number', label: 'Unit Number' },
  { value: 'record_link', label: 'Link to Table' },
]

export function AddColumnDialog({ open, onOpenChange, itemType }: AddColumnDialogProps) {
  const queryClient = useQueryClient()
  const [name, setName] = useState('')
  const [dataType, setDataType] = useState('text')
  const [isRequired, setIsRequired] = useState(false)
  const [config, setConfig] = useState<FieldConfig>({})
  const [enumOptions, setEnumOptions] = useState<string[]>([])
  const [newOption, setNewOption] = useState('')

  const { data: allItemTypes = [] } = useQuery({
    queryKey: ['itemTypes'],
    queryFn: listItemTypes,
  })

  // Reset form when dialog opens/closes
  useEffect(() => {
    if (open) {
      setName('')
      setDataType('text')
      setIsRequired(false)
      setConfig({})
      setEnumOptions([])
      setNewOption('')
    }
  }, [open])

  // Auto-populate name when target table is selected for record_link
  useEffect(() => {
    if (dataType === 'record_link' && config.target_item_type_id) {
      const targetType = allItemTypes.find((t) => t.id === config.target_item_type_id)
      if (targetType) {
        setName(targetType.name)
      }
    }
  }, [dataType, config.target_item_type_id, allItemTypes])

  const mutation = useMutation({
    mutationFn: (data: CreateFieldDefinition) => createField(itemType.slug, data),
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['itemType', itemType.slug] })
      queryClient.invalidateQueries({ queryKey: ['items', itemType.slug] })
      toast.success(`Added field "${name}"`)
      onOpenChange(false)
    },
    onError: (error: Error) => {
      toast.error(error.message)
    },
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
    }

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

  const isValid = () => {
    if (!name.trim()) return false
    switch (dataType) {
      case 'enum':
        return enumOptions.length > 0
      case 'unit_number':
        return !!config.unit
      case 'record_link':
        return !!config.target_item_type_id && !!config.display_field_key
      default:
        return true
    }
  }

  // Get target type fields for record_link display field selection
  const targetType = allItemTypes.find((t) => t.id === config.target_item_type_id)
  const targetFields = targetType?.fields.filter((f) => f.data_type !== 'record_link') || []

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="max-w-md">
        <DialogHeader>
          <DialogTitle>Add Column</DialogTitle>
          <DialogDescription>Add a new field to {itemType.name}</DialogDescription>
        </DialogHeader>

        <div className="space-y-4 py-4">
          <div className="grid gap-2">
            <Label htmlFor="data-type">Data Type</Label>
            <Select value={dataType} onValueChange={setDataType}>
              <SelectTrigger id="data-type">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {DATA_TYPES.map((dt) => (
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
                  onValueChange={(v) => setConfig({ ...config, target_item_type_id: v, display_field_key: undefined })}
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

          {dataType !== 'record_link' && (
            <div className="flex items-center justify-between">
              <Label htmlFor="required">Required</Label>
              <Switch
                id="required"
                checked={isRequired}
                onCheckedChange={setIsRequired}
              />
            </div>
          )}
        </div>

        <DialogFooter>
          <Button variant="outline" onClick={() => onOpenChange(false)}>
            Cancel
          </Button>
          <Button onClick={handleSubmit} disabled={!isValid() || mutation.isPending}>
            {mutation.isPending ? 'Adding...' : 'Add Column'}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
