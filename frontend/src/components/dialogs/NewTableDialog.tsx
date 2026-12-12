import { useState } from 'react'
import { useMutation, useQueryClient } from '@tanstack/react-query'
import { useNavigate } from 'react-router-dom'
import { toast } from 'sonner'
import { createItemType } from '@/api/client'
import type { CreateItemType, CreateFieldDefinition, IdMode } from '@/api/types'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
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
import { X } from 'lucide-react'
import { cn } from '@/lib/utils'
import { TABLE_ICON_NAMES } from '@/lib/tableIcons'

interface NewTableDialogProps {
  open: boolean
  onOpenChange: (open: boolean) => void
}

export function NewTableDialog({ open, onOpenChange }: NewTableDialogProps) {
  const queryClient = useQueryClient()
  const navigate = useNavigate()
  const [name, setName] = useState('')
  const [codePrefix, setCodePrefix] = useState('')
  const [idMode, setIdMode] = useState<IdMode>('user')
  const [description, setDescription] = useState('')
  const [icon, setIcon] = useState('table')
  const [fields, setFields] = useState<CreateFieldDefinition[]>([])
  const [newFieldName, setNewFieldName] = useState('')
  const [newFieldType, setNewFieldType] = useState('text')

  const mutation = useMutation({
    mutationFn: (data: CreateItemType) => createItemType(data),
    onSuccess: (result) => {
      queryClient.invalidateQueries({ queryKey: ['itemTypes'] })
      toast.success(`Created table "${result.name}"`)
      onOpenChange(false)
      resetForm()
      navigate(`/t/${result.slug}`)
    },
    onError: (error: Error) => {
      toast.error(error.message)
    },
  })

  const resetForm = () => {
    setName('')
    setCodePrefix('')
    setIdMode('user')
    setDescription('')
    setIcon('table')
    setFields([])
    setNewFieldName('')
    setNewFieldType('text')
  }

  const handleNameChange = (value: string) => {
    setName(value)
    // Auto-generate code prefix
    const prefix = value
      .toUpperCase()
      .replace(/[^A-Z]/g, '')
      .slice(0, 4)
    if (prefix.length >= 2) {
      setCodePrefix(prefix)
    }
  }

  const addField = () => {
    if (!newFieldName.trim()) return
    setFields([
      ...fields,
      {
        name: newFieldName.trim(),
        data_type: newFieldType,
        is_required: false,
      },
    ])
    setNewFieldName('')
    setNewFieldType('text')
  }

  const removeField = (index: number) => {
    setFields(fields.filter((_, i) => i !== index))
  }

  const handleSubmit = () => {
    mutation.mutate({
      name,
      id_mode: idMode,
      code_prefix: idMode === 'auto' ? codePrefix : undefined,
      description: description || undefined,
      icon,
      fields: fields.length > 0 ? fields : undefined,
    })
  }

  const isValid = name.trim().length > 0 && (idMode === 'user' || codePrefix.length >= 2)

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="max-w-lg">
        <DialogHeader>
          <DialogTitle>Create New Table</DialogTitle>
          <DialogDescription>Define a new table structure for your data.</DialogDescription>
        </DialogHeader>

        <div className="space-y-4 py-4">
          <div className="grid gap-4">
            <div className="grid gap-2">
              <Label htmlFor="name">Table Name</Label>
              <Input
                id="name"
                placeholder="e.g., Equipment List"
                value={name}
                onChange={(e) => handleNameChange(e.target.value)}
              />
            </div>

            <div className="grid gap-2">
              <Label>Record IDs</Label>
              <div className="grid grid-cols-2 gap-2" role="radiogroup" aria-label="Record IDs">
                {(
                  [
                    ['user', 'Our own numbers', 'e.g. existing part numbers'],
                    [
                      'auto',
                      'Generate codes',
                      `${codePrefix || 'PRT'}-001, ${codePrefix || 'PRT'}-002, ...`,
                    ],
                  ] as const
                ).map(([mode, title, hint]) => (
                  <button
                    key={mode}
                    type="button"
                    role="radio"
                    aria-checked={idMode === mode}
                    onClick={() => setIdMode(mode)}
                    className={cn(
                      'rounded-md border p-3 text-left text-sm transition-colors',
                      idMode === mode ? 'border-primary bg-accent' : 'hover:bg-accent/50'
                    )}
                  >
                    <div className="font-medium">{title}</div>
                    <div className="text-xs text-muted-foreground">{hint}</div>
                  </button>
                ))}
              </div>
            </div>

            <div className="grid grid-cols-2 gap-4">
              {idMode === 'auto' ? (
                <div className="grid gap-2">
                  <Label htmlFor="code_prefix">Code Prefix</Label>
                  <Input
                    id="code_prefix"
                    placeholder="e.g., EQP"
                    value={codePrefix}
                    onChange={(e) => setCodePrefix(e.target.value.toUpperCase())}
                    maxLength={10}
                  />
                </div>
              ) : (
                <div />
              )}

              <div className="grid gap-2">
                <Label htmlFor="icon">Icon</Label>
                <Select value={icon} onValueChange={setIcon}>
                  <SelectTrigger id="icon">
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    {TABLE_ICON_NAMES.map((i) => (
                      <SelectItem key={i} value={i}>
                        {i}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              </div>
            </div>

            <div className="grid gap-2">
              <Label htmlFor="description">Description (optional)</Label>
              <Input
                id="description"
                placeholder="Brief description of this table"
                value={description}
                onChange={(e) => setDescription(e.target.value)}
              />
            </div>
          </div>

          <div className="border-t pt-4">
            <Label>Initial Fields (optional)</Label>
            <p className="text-xs text-muted-foreground mb-2">
              Add fields now or later from the table view.
            </p>

            {fields.length > 0 && (
              <div className="space-y-2 mb-4">
                {fields.map((field, index) => (
                  <div key={index} className="flex items-center gap-2 p-2 border rounded-md">
                    <span className="flex-1">{field.name}</span>
                    <span className="text-xs text-muted-foreground">{field.data_type}</span>
                    <Button
                      variant="ghost"
                      size="icon"
                      className="h-6 w-6"
                      onClick={() => removeField(index)}
                    >
                      <X className="h-3 w-3" />
                    </Button>
                  </div>
                ))}
              </div>
            )}

            <div className="flex gap-2">
              <Input
                placeholder="Field name"
                value={newFieldName}
                onChange={(e) => setNewFieldName(e.target.value)}
                onKeyDown={(e) => e.key === 'Enter' && addField()}
              />
              <Select value={newFieldType} onValueChange={setNewFieldType}>
                <SelectTrigger className="w-32">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem value="text">Text</SelectItem>
                  <SelectItem value="number">Number</SelectItem>
                  <SelectItem value="boolean">Boolean</SelectItem>
                  <SelectItem value="date">Date</SelectItem>
                </SelectContent>
              </Select>
              <Button variant="outline" onClick={addField}>
                Add
              </Button>
            </div>
          </div>
        </div>

        <DialogFooter>
          <Button variant="outline" onClick={() => onOpenChange(false)}>
            Cancel
          </Button>
          <Button onClick={handleSubmit} disabled={!isValid || mutation.isPending}>
            {mutation.isPending ? 'Creating...' : 'Create Table'}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
