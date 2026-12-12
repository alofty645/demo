import { useEffect, useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useNavigate } from 'react-router-dom'
import { toast } from 'sonner'
import { ApiRequestError, createBaseline, listItemTypes } from '@/api/client'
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
import { firstDetail } from '@/lib/links'
import { cn } from '@/lib/utils'

interface SaveBaselineDialogProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  /** Table to baseline; when absent the dialog asks for one. */
  typeSlug?: string
  /** Records the grid is showing when it is filtered; null when it shows them all. */
  filteredIds?: string[] | null
}

/** Name and save a baseline: the table (or the filtered records) at their revisions now. */
export function SaveBaselineDialog({
  open,
  onOpenChange,
  typeSlug,
  filteredIds,
}: SaveBaselineDialogProps) {
  const navigate = useNavigate()
  const queryClient = useQueryClient()
  const { data: itemTypes = [] } = useQuery({ queryKey: ['itemTypes'], queryFn: listItemTypes })
  const [slug, setSlug] = useState(typeSlug ?? '')
  const [name, setName] = useState('')
  const [description, setDescription] = useState('')
  const [onlyFiltered, setOnlyFiltered] = useState(false)
  const [error, setError] = useState<string | null>(null)

  useEffect(() => {
    if (open) {
      setSlug(typeSlug ?? '')
      setName('')
      setDescription('')
      setOnlyFiltered(!!filteredIds)
      setError(null)
    }
  }, [open, typeSlug, filteredIds])

  const table = itemTypes.find((t) => t.slug === slug)
  const useFilter = onlyFiltered && !!filteredIds
  const count = useFilter ? filteredIds!.length : (table?.item_count ?? 0)

  const mutation = useMutation({
    mutationFn: () =>
      createBaseline(slug, {
        name: name.trim(),
        description: description.trim() || undefined,
        item_ids: useFilter ? filteredIds! : undefined,
      }),
    onSuccess: (baseline) => {
      for (const key of ['baselines', 'activity', 'itemAudit']) {
        queryClient.invalidateQueries({ queryKey: [key] })
      }
      onOpenChange(false)
      toast.success(`Saved baseline "${baseline.name}" with ${baseline.record_count} records`, {
        action: { label: 'View', onClick: () => navigate(`/baselines/${baseline.id}`) },
      })
    },
    onError: (e) => {
      const details = e instanceof ApiRequestError ? e.details : undefined
      setError(firstDetail(details) ?? (e as Error).message)
    },
  })

  const canSave = !!slug && !!name.trim() && count > 0 && !mutation.isPending

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="max-w-md">
        <DialogHeader>
          <DialogTitle>Save a baseline</DialogTitle>
          <DialogDescription>
            Freezes each record at the revision and values it has now, so you can come back and see
            exactly what changed since.
          </DialogDescription>
        </DialogHeader>
        <div className="grid gap-4 py-2">
          {!typeSlug && (
            <div className="grid gap-2">
              <Label htmlFor="baseline-table">Table</Label>
              <Select value={slug} onValueChange={setSlug}>
                <SelectTrigger id="baseline-table">
                  <SelectValue placeholder="Choose a table" />
                </SelectTrigger>
                <SelectContent>
                  {itemTypes.map((t) => (
                    <SelectItem key={t.slug} value={t.slug}>
                      {t.name} ({t.item_count} records)
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </div>
          )}
          <div className="grid gap-2">
            <Label htmlFor="baseline-name">Name</Label>
            <Input
              id="baseline-name"
              autoFocus
              placeholder="e.g. Design review 1"
              value={name}
              maxLength={100}
              onChange={(e) => setName(e.target.value)}
              onKeyDown={(e) => e.key === 'Enter' && canSave && mutation.mutate()}
              aria-invalid={!!error}
            />
          </div>
          <div className="grid gap-2">
            <Label htmlFor="baseline-description">Why (optional)</Label>
            <Textarea
              id="baseline-description"
              rows={2}
              placeholder="e.g. Configuration sent to the customer for sign-off"
              value={description}
              onChange={(e) => setDescription(e.target.value)}
            />
          </div>
          {filteredIds && table && (
            <div className="grid gap-1.5 text-sm" role="radiogroup" aria-label="Records">
              <ScopeOption
                checked={!onlyFiltered}
                onSelect={() => setOnlyFiltered(false)}
                label={`All ${table.item_count} records in ${table.name}`}
              />
              <ScopeOption
                checked={onlyFiltered}
                onSelect={() => setOnlyFiltered(true)}
                label={`Only the ${filteredIds.length} records the grid is showing`}
              />
            </div>
          )}
          {table && !filteredIds && (
            <p className="text-sm text-muted-foreground">
              All {count} records in {table.name}, at their latest revisions.
            </p>
          )}
          {error && <p className="text-sm text-destructive">{error}</p>}
        </div>
        <DialogFooter>
          <Button variant="outline" onClick={() => onOpenChange(false)}>
            Cancel
          </Button>
          <Button onClick={() => mutation.mutate()} disabled={!canSave}>
            {mutation.isPending ? 'Saving…' : `Save baseline of ${count} records`}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}

function ScopeOption({
  checked,
  onSelect,
  label,
}: {
  checked: boolean
  onSelect: () => void
  label: string
}) {
  return (
    <button
      type="button"
      role="radio"
      aria-checked={checked}
      onClick={onSelect}
      className={cn(
        'flex items-center gap-2 rounded-md border px-3 py-2 text-left',
        checked ? 'border-primary bg-primary/5' : 'hover:bg-muted/50'
      )}
    >
      <span
        className={cn(
          'h-3.5 w-3.5 rounded-full border',
          checked ? 'border-primary bg-primary' : 'border-muted-foreground'
        )}
      />
      {label}
    </button>
  )
}
