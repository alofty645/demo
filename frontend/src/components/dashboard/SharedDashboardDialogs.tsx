import { useEffect, useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useNavigate } from 'react-router-dom'
import { toast } from 'sonner'
import { LayoutDashboard, Plus } from 'lucide-react'
import {
  addSharedChart,
  openSharedDashboardDraft,
  createSharedDashboard,
  listSharedDashboards,
  updateSharedDashboard,
} from '@/api/client'
import type { ChartInput, SharedDashboardInfo } from '@/api/types'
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
import { cn } from '@/lib/utils'

/** Create a shared dashboard, or rename one when `dashboard` is given. */
export function DashboardDetailsDialog({
  open,
  onOpenChange,
  dashboard,
  onSaved,
  draft,
}: {
  open: boolean
  onOpenChange: (open: boolean) => void
  dashboard?: SharedDashboardInfo | null
  onSaved?: (d: SharedDashboardInfo) => void
  /** Renaming goes into this draft */
  draft?: string | null
}) {
  const queryClient = useQueryClient()
  const [name, setName] = useState('')
  const [description, setDescription] = useState('')

  useEffect(() => {
    if (open) {
      setName(dashboard?.name ?? '')
      setDescription(dashboard?.description ?? '')
    }
  }, [open, dashboard])

  const save = useMutation({
    mutationFn: () => {
      const input = { name: name.trim(), description: description.trim() || null }
      return dashboard
        ? updateSharedDashboard(dashboard.id, input, draft)
        : createSharedDashboard(input)
    },
    onSuccess: (d) => {
      queryClient.invalidateQueries({ queryKey: ['sharedDashboards'] })
      queryClient.invalidateQueries({ queryKey: ['sharedDashboard', d.id] })
      onOpenChange(false)
      onSaved?.(d)
    },
    onError: (e: Error) => toast.error(e.message),
  })

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="max-w-md">
        <DialogHeader>
          <DialogTitle>{dashboard ? 'Rename dashboard' : 'New shared dashboard'}</DialogTitle>
          <DialogDescription>
            A page of charts from any tables, such as a programme or product overview. Everyone sees
            the same dashboard.
          </DialogDescription>
        </DialogHeader>
        <form
          className="space-y-4 py-2"
          onSubmit={(e) => {
            e.preventDefault()
            if (name.trim()) save.mutate()
          }}
        >
          <div className="grid gap-2">
            <Label htmlFor="dash-name">Name</Label>
            <Input
              id="dash-name"
              autoFocus
              maxLength={120}
              placeholder="e.g., HX-200 programme overview"
              value={name}
              onChange={(e) => setName(e.target.value)}
            />
          </div>
          <div className="grid gap-2">
            <Label htmlFor="dash-description">Description (optional)</Label>
            <Textarea
              id="dash-description"
              maxLength={500}
              rows={2}
              value={description}
              onChange={(e) => setDescription(e.target.value)}
            />
          </div>
          <DialogFooter>
            <Button type="button" variant="outline" onClick={() => onOpenChange(false)}>
              Cancel
            </Button>
            <Button type="submit" disabled={!name.trim() || save.isPending}>
              {dashboard ? 'Save' : 'Create'}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}

/** Copy one table chart onto a shared dashboard (an existing one or a new one). */
export function CopyToDashboardDialog({
  open,
  onOpenChange,
  table,
  chart,
}: {
  open: boolean
  onOpenChange: (open: boolean) => void
  table: string
  chart: ChartInput | null
}) {
  const navigate = useNavigate()
  const queryClient = useQueryClient()
  const [creating, setCreating] = useState(false)
  const { data: dashboards = [], isLoading } = useQuery({
    queryKey: ['sharedDashboards'],
    queryFn: listSharedDashboards,
    enabled: open,
  })

  // The copy goes into the person's draft of that dashboard, to submit for approval
  const copy = useMutation({
    mutationFn: async (d: SharedDashboardInfo) => {
      const draft = await openSharedDashboardDraft(d.id)
      await addSharedChart(d.id, { ...chart!, table }, draft.id)
      return draft.id
    },
    onSuccess: (draftId, d) => {
      queryClient.invalidateQueries({ queryKey: ['sharedDashboards'] })
      queryClient.invalidateQueries({ queryKey: ['sharedDashboard', d.id] })
      onOpenChange(false)
      toast.success(`Added "${chart?.title}" to your draft of ${d.name}`, {
        description: 'Submit the draft for approval to put it live.',
        action: {
          label: 'Open draft',
          onClick: () => navigate(`/dashboards/${d.id}?draft=${draftId}`),
        },
      })
    },
    onError: (e: Error) => toast.error(e.message),
  })

  return (
    <>
      <Dialog open={open && !creating} onOpenChange={onOpenChange}>
        <DialogContent className="max-w-md">
          <DialogHeader>
            <DialogTitle>Add to a shared dashboard</DialogTitle>
            <DialogDescription>
              A copy of "{chart?.title}" goes into your draft of the dashboard you pick, ready to
              submit for approval; this table's chart stays as it is.
            </DialogDescription>
          </DialogHeader>
          <div className="space-y-1 max-h-72 overflow-auto py-1">
            {isLoading && <p className="text-sm text-muted-foreground">Loading…</p>}
            {dashboards.map((d) => (
              <button
                key={d.id}
                className={cn(
                  'w-full text-left rounded-md border px-3 py-2 hover:bg-accent flex items-center gap-2',
                  copy.isPending && 'opacity-60'
                )}
                disabled={copy.isPending}
                onClick={() => copy.mutate(d)}
              >
                <LayoutDashboard className="h-4 w-4 text-muted-foreground shrink-0" />
                <span className="truncate font-medium">{d.name}</span>
                <span className="ml-auto text-xs text-muted-foreground shrink-0">
                  {d.chart_count} {d.chart_count === 1 ? 'chart' : 'charts'}
                </span>
              </button>
            ))}
          </div>
          <DialogFooter>
            <Button variant="outline" onClick={() => setCreating(true)}>
              <Plus className="h-4 w-4 mr-1" />
              New dashboard
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
      <DashboardDetailsDialog
        open={open && creating}
        onOpenChange={(o) => {
          setCreating(o)
          if (!o && !copy.isPending) onOpenChange(false)
        }}
        onSaved={(d) => copy.mutate(d)}
      />
    </>
  )
}
