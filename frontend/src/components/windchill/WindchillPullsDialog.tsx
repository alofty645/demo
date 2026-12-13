import { useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { toast } from 'sonner'
import { Pause, Pencil, Play, Plus, Search, Trash2 } from 'lucide-react'
import {
  ApiRequestError,
  createWindchillPull,
  deleteWindchillPull,
  listWindchillPulls,
  previewWindchillPull,
  updateWindchillPull,
} from '@/api/client'
import type {
  WindchillKind,
  WindchillPull,
  WindchillPullInput,
  WindchillPullPreview,
} from '@/api/types'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { timeAgo } from '@/lib/windchill'

const KINDS: { value: WindchillKind; label: string; plural: string }[] = [
  { value: 'part', label: 'Parts', plural: 'parts' },
  { value: 'document', label: 'Documents', plural: 'documents' },
  { value: 'change_notice', label: 'Change notices', plural: 'change notices' },
]

/** Common Windchill lifecycle state keys; the pull matches each object's latest version. */
const STATES: { value: string; label: string }[] = [
  { value: 'INWORK', label: 'In Work' },
  { value: 'UNDERREVIEW', label: 'Under Review' },
  { value: 'RELEASED', label: 'Released' },
  { value: 'IMPLEMENTATION', label: 'Implementation' },
  { value: 'RESOLVED', label: 'Resolved' },
  { value: 'CANCELLED', label: 'Cancelled' },
]

const ANY = '__any__'

function errorText(e: unknown, fallback: string) {
  if (e instanceof ApiRequestError) {
    const details = e.details ? Object.values(e.details).join(' ') : ''
    return details || e.message
  }
  return fallback
}

function describe(pull: {
  type: WindchillKind
  number_prefix?: string | null
  name_contains?: string | null
  state?: string | null
}) {
  const noun = KINDS.find((k) => k.value === pull.type)?.plural ?? pull.type
  const parts = [`All ${noun}`]
  if (pull.number_prefix) parts.push(`numbered ${pull.number_prefix}…`)
  if (pull.name_contains) parts.push(`with "${pull.name_contains}" in the name`)
  if (pull.state) {
    const label = STATES.find((s) => s.value === pull.state)?.label ?? pull.state
    parts.push(`now ${label}`)
  }
  return parts.join(', ')
}

/**
 * Scheduled pulls: whole Windchill sets (every change notice, every part
 * numbered HX-, ...) copied into the read-only Windchill tables on each sync,
 * so dashboards count the whole set and not only what someone linked.
 */
export function WindchillPullsDialog({
  open,
  onOpenChange,
  syncMinutes,
}: {
  open: boolean
  onOpenChange: (open: boolean) => void
  syncMinutes: number | null
}) {
  const queryClient = useQueryClient()
  const [editing, setEditing] = useState<WindchillPull | 'new' | null>(null)
  const { data: pulls = [], isLoading } = useQuery({
    queryKey: ['windchillPulls'],
    queryFn: listWindchillPulls,
    enabled: open,
  })

  const refresh = () => queryClient.invalidateQueries({ queryKey: ['windchillPulls'] })
  const toggle = useMutation({
    mutationFn: (p: WindchillPull) => updateWindchillPull(p.id, { enabled: !p.enabled }),
    onSuccess: refresh,
    onError: (e) => toast.error(errorText(e, 'Could not change the pull')),
  })
  const remove = useMutation({
    mutationFn: (p: WindchillPull) => deleteWindchillPull(p.id),
    onSuccess: () => {
      refresh()
      toast.success('Pull removed. Records already copied in stay.')
    },
    onError: (e) => toast.error(errorText(e, 'Could not remove the pull')),
  })

  return (
    <Dialog
      open={open}
      onOpenChange={(o) => {
        onOpenChange(o)
        if (!o) setEditing(null)
      }}
    >
      <DialogContent className="max-w-2xl">
        <DialogHeader>
          <DialogTitle>Scheduled Windchill pulls</DialogTitle>
          <DialogDescription>
            Copy whole sets from Windchill on every sync (
            {syncMinutes ? `every ${syncMinutes} min` : 'when someone presses Sync now'}), so
            dashboards count all of them, not only the ones someone linked. Read-only: nothing is
            written back to Windchill.
          </DialogDescription>
        </DialogHeader>

        {editing ? (
          <PullForm
            pull={editing === 'new' ? null : editing}
            onDone={() => {
              setEditing(null)
              refresh()
            }}
            onCancel={() => setEditing(null)}
          />
        ) : (
          <div className="space-y-3">
            {isLoading ? (
              <p className="text-sm text-muted-foreground">Loading…</p>
            ) : pulls.length === 0 ? (
              <p className="text-sm text-muted-foreground">
                No pulls yet. Only objects someone links to, or looks up, are copied in.
              </p>
            ) : (
              <ul className="divide-y rounded-md border" data-testid="windchill-pulls">
                {pulls.map((p) => (
                  <li key={p.id} className="flex items-start gap-3 p-3 text-sm">
                    <div className="flex-1 min-w-0">
                      <div className="flex items-center gap-2">
                        <span className="font-medium truncate">{p.name}</span>
                        {!p.enabled && <Badge variant="secondary">Paused</Badge>}
                      </div>
                      <div className="text-xs text-muted-foreground">{describe(p)}</div>
                      <div className="text-xs mt-0.5">
                        {p.last_error ? (
                          <span className="text-destructive-foreground">
                            Last pull failed: {p.last_error}
                          </span>
                        ) : p.last_run_at ? (
                          <span className="text-muted-foreground">
                            {p.last_found ?? 0} in Windchill, {p.last_added ?? 0} new ·{' '}
                            {timeAgo(p.last_run_at)}
                          </span>
                        ) : (
                          <span className="text-muted-foreground">Runs with the next sync</span>
                        )}
                      </div>
                    </div>
                    <Button
                      size="icon"
                      variant="ghost"
                      className="h-7 w-7"
                      title={p.enabled ? 'Pause' : 'Resume'}
                      onClick={() => toggle.mutate(p)}
                    >
                      {p.enabled ? (
                        <Pause className="h-3.5 w-3.5" />
                      ) : (
                        <Play className="h-3.5 w-3.5" />
                      )}
                    </Button>
                    <Button
                      size="icon"
                      variant="ghost"
                      className="h-7 w-7"
                      title="Edit"
                      onClick={() => setEditing(p)}
                    >
                      <Pencil className="h-3.5 w-3.5" />
                    </Button>
                    <Button
                      size="icon"
                      variant="ghost"
                      className="h-7 w-7"
                      title="Remove (records already copied in stay)"
                      onClick={() => remove.mutate(p)}
                    >
                      <Trash2 className="h-3.5 w-3.5" />
                    </Button>
                  </li>
                ))}
              </ul>
            )}
            <Button size="sm" onClick={() => setEditing('new')}>
              <Plus className="h-4 w-4 mr-1" />
              New pull
            </Button>
          </div>
        )}
      </DialogContent>
    </Dialog>
  )
}

function PullForm({
  pull,
  onDone,
  onCancel,
}: {
  pull: WindchillPull | null
  onDone: () => void
  onCancel: () => void
}) {
  const [name, setName] = useState(pull?.name ?? '')
  const [kind, setKind] = useState<WindchillKind>(pull?.type ?? 'change_notice')
  const [prefix, setPrefix] = useState(pull?.number_prefix ?? '')
  const [contains, setContains] = useState(pull?.name_contains ?? '')
  const [state, setState] = useState(pull?.state ?? ANY)
  const [max, setMax] = useState(String(pull?.max_objects ?? 1000))
  const [preview, setPreview] = useState<WindchillPullPreview | null>(null)

  const input = (): WindchillPullInput => ({
    name: name.trim(),
    type: kind,
    number_prefix: prefix.trim() || null,
    name_contains: contains.trim() || null,
    state: state === ANY ? null : state,
    max_objects: Number(max) || 1000,
  })

  const check = useMutation({
    mutationFn: () => previewWindchillPull(input()),
    onSuccess: setPreview,
    onError: (e) => toast.error(errorText(e, 'Could not ask Windchill')),
  })
  const save = useMutation({
    mutationFn: () => (pull ? updateWindchillPull(pull.id, input()) : createWindchillPull(input())),
    onSuccess: () => {
      toast.success(pull ? 'Pull saved' : 'Pull added. It runs with the next sync.')
      onDone()
    },
    onError: (e) => toast.error(errorText(e, 'Could not save the pull')),
  })

  const changed = () => setPreview(null)

  return (
    <form
      className="space-y-3"
      onSubmit={(e) => {
        e.preventDefault()
        save.mutate()
      }}
    >
      <div className="space-y-1">
        <Label htmlFor="pull-name">Name</Label>
        <Input
          id="pull-name"
          value={name}
          placeholder="All change notices"
          onChange={(e) => setName(e.target.value)}
        />
      </div>
      <div className="grid grid-cols-2 gap-3">
        <div className="space-y-1">
          <Label>Copy in</Label>
          <Select
            value={kind}
            onValueChange={(v) => {
              setKind(v as WindchillKind)
              changed()
            }}
          >
            <SelectTrigger>
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {KINDS.map((k) => (
                <SelectItem key={k.value} value={k.value}>
                  {k.label}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>
        <div className="space-y-1">
          <Label>State now</Label>
          <Select
            value={state}
            onValueChange={(v) => {
              setState(v)
              changed()
            }}
          >
            <SelectTrigger>
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value={ANY}>Any state</SelectItem>
              {STATES.map((s) => (
                <SelectItem key={s.value} value={s.value}>
                  {s.label}
                </SelectItem>
              ))}
              {state !== ANY && !STATES.some((s) => s.value === state) && (
                <SelectItem value={state}>{state}</SelectItem>
              )}
            </SelectContent>
          </Select>
        </div>
        <div className="space-y-1">
          <Label htmlFor="pull-prefix">Number starts with</Label>
          <Input
            id="pull-prefix"
            value={prefix}
            placeholder="Any number"
            onChange={(e) => {
              setPrefix(e.target.value)
              changed()
            }}
          />
        </div>
        <div className="space-y-1">
          <Label htmlFor="pull-contains">Name contains</Label>
          <Input
            id="pull-contains"
            value={contains}
            placeholder="Any name"
            onChange={(e) => {
              setContains(e.target.value)
              changed()
            }}
          />
        </div>
        <div className="space-y-1">
          <Label htmlFor="pull-max">At most</Label>
          <Input
            id="pull-max"
            type="number"
            min={1}
            max={5000}
            value={max}
            onChange={(e) => setMax(e.target.value)}
          />
        </div>
      </div>

      <div className="rounded-md border p-3 text-sm space-y-1">
        <div className="flex items-center gap-2">
          <span className="flex-1 text-muted-foreground">
            {describe({ ...input(), type: kind })}
          </span>
          <Button
            type="button"
            size="sm"
            variant="outline"
            disabled={check.isPending}
            onClick={() => check.mutate()}
          >
            <Search className="h-3.5 w-3.5 mr-1" />
            {check.isPending ? 'Asking Windchill…' : 'How many match?'}
          </Button>
        </div>
        {preview && (
          <div data-testid="pull-preview">
            <div>
              {preview.more ? `More than ${preview.count}` : preview.count}{' '}
              {preview.count === 1 ? 'object matches' : 'objects match'} in Windchill now
              {preview.count > (Number(max) || 1000) &&
                `; only the first ${Number(max) || 1000} will be copied in`}
              .
            </div>
            {preview.examples.length > 0 && (
              <ul className="text-xs text-muted-foreground">
                {preview.examples.map((ex) => (
                  <li key={ex.number}>
                    <span className="font-mono">{ex.number}</span> {ex.name} · {ex.revision} ·{' '}
                    {ex.state}
                  </li>
                ))}
              </ul>
            )}
          </div>
        )}
      </div>

      <div className="flex justify-end gap-2">
        <Button type="button" variant="ghost" onClick={onCancel}>
          Cancel
        </Button>
        <Button type="submit" disabled={!name.trim() || save.isPending}>
          {pull ? 'Save' : 'Add pull'}
        </Button>
      </div>
    </form>
  )
}
