import { useEffect, useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useNavigate } from 'react-router-dom'
import { toast } from 'sonner'
import { ApiRequestError, createBaseline, createMultiBaseline, listItemTypes } from '@/api/client'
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
import { Check } from 'lucide-react'
import { tableIcon } from '@/lib/tableIcons'
import { firstDetail } from '@/lib/links'
import { cn } from '@/lib/utils'

interface SaveBaselineDialogProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  /** Table to baseline; when absent the dialog asks which tables (one or several). */
  typeSlug?: string
  /** Records the grid is showing when it is filtered; null when it shows them all. */
  filteredIds?: string[] | null
}

/**
 * Name and save a baseline: one table (or its filtered records), or from the
 * Baselines page any set of whole tables, such as a whole product.
 */
export function SaveBaselineDialog({
  open,
  onOpenChange,
  typeSlug,
  filteredIds,
}: SaveBaselineDialogProps) {
  const navigate = useNavigate()
  const queryClient = useQueryClient()
  const { data: allTypes = [] } = useQuery({ queryKey: ['itemTypes'], queryFn: listItemTypes })
  // An empty table has nothing to freeze; listing it only adds "0 records" lines
  const itemTypes = allTypes.filter((t) => t.item_count > 0 || t.slug === typeSlug)
  // Tables picked on the Baselines page; the table's own button fixes typeSlug
  const [picked, setPicked] = useState<string[]>([])
  const [name, setName] = useState('')
  const [description, setDescription] = useState('')
  const [onlyFiltered, setOnlyFiltered] = useState(false)
  const [error, setError] = useState<string | null>(null)

  useEffect(() => {
    if (open) {
      setPicked([])
      setName('')
      setDescription('')
      setOnlyFiltered(!!filteredIds)
      setError(null)
    }
  }, [open, typeSlug, filteredIds])

  const table = typeSlug ? itemTypes.find((t) => t.slug === typeSlug) : undefined
  const useFilter = onlyFiltered && !!filteredIds
  const count = typeSlug
    ? useFilter
      ? filteredIds!.length
      : (table?.item_count ?? 0)
    : itemTypes.filter((t) => picked.includes(t.slug)).reduce((n, t) => n + t.item_count, 0)
  const toggle = (slug: string) =>
    setPicked((p) => (p.includes(slug) ? p.filter((s) => s !== slug) : [...p, slug]))
  const allPicked = itemTypes.length > 0 && picked.length === itemTypes.length

  const mutation = useMutation({
    mutationFn: () =>
      typeSlug
        ? createBaseline(typeSlug, {
            name: name.trim(),
            description: description.trim() || undefined,
            item_ids: useFilter ? filteredIds! : undefined,
          })
        : createMultiBaseline({
            name: name.trim(),
            description: description.trim() || undefined,
            tables: picked,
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

  const canSave =
    (!!typeSlug || picked.length > 0) && !!name.trim() && count > 0 && !mutation.isPending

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
          {!typeSlug && (
            <div className="grid gap-2">
              <div className="flex items-center justify-between">
                <Label>Tables</Label>
                <button
                  type="button"
                  className="text-xs text-primary hover:underline"
                  onClick={() => setPicked(allPicked ? [] : itemTypes.map((t) => t.slug))}
                >
                  {allPicked ? 'Clear' : 'All tables (whole product)'}
                </button>
              </div>
              <div className="grid gap-1" role="group" aria-label="Tables">
                {itemTypes.map((t) => {
                  const on = picked.includes(t.slug)
                  const Icon = tableIcon(t.icon)
                  return (
                    <button
                      key={t.slug}
                      type="button"
                      role="checkbox"
                      aria-checked={on}
                      onClick={() => toggle(t.slug)}
                      className={cn(
                        'flex items-center gap-2 rounded-md border px-3 py-1.5 text-left text-sm',
                        on ? 'border-primary bg-primary/5' : 'hover:bg-muted/50'
                      )}
                    >
                      <span
                        className={cn(
                          'h-4 w-4 rounded-sm border flex items-center justify-center',
                          on ? 'border-primary bg-primary text-primary-foreground' : ''
                        )}
                      >
                        {on && <Check className="h-3 w-3" />}
                      </span>
                      <Icon className="h-4 w-4 text-muted-foreground" />
                      {t.name}
                      <span className="ml-auto text-xs text-muted-foreground">
                        {t.item_count} records
                      </span>
                    </button>
                  )
                })}
              </div>
              {picked.length > 0 && (
                <p className="text-sm text-muted-foreground">
                  Every record in{' '}
                  {picked.length === 1 ? 'that table' : `these ${picked.length} tables`}, at their
                  latest revisions.
                </p>
              )}
            </div>
          )}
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
