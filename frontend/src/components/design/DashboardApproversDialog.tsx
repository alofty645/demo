import { useEffect, useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { toast } from 'sonner'
import { ChevronDown, User as UserIcon, Users } from 'lucide-react'
import {
  getDashboardFlow,
  getDashboardOwner,
  listGroups,
  listUsers,
  putDashboardFlow,
  putDashboardOwner,
} from '@/api/client'
import type { OwnerRef } from '@/api/types'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { OwnerPicker } from '@/components/owners/OwnerPicker'
import { cn } from '@/lib/utils'

/**
 * Who owns a shared dashboard and who approves changes to it (one step:
 * any of the people and groups picked, or any approver when none are).
 * With a draft, the choice goes into it and is itself approved by the flow in
 * force now; without one it is shown read only.
 */
export function DashboardApproversDialog({
  open,
  onOpenChange,
  dashboardId,
  draft,
  onSaved,
}: {
  open: boolean
  onOpenChange: (open: boolean) => void
  dashboardId: string
  draft: string | null
  onSaved: () => void
}) {
  const queryClient = useQueryClient()
  const { data: users = [] } = useQuery({ queryKey: ['users'], queryFn: listUsers, enabled: open })
  const { data: groups = [] } = useQuery({
    queryKey: ['groups'],
    queryFn: listGroups,
    enabled: open,
  })
  const { data: owner } = useQuery({
    queryKey: ['dashboardOwner', dashboardId, draft],
    queryFn: () => getDashboardOwner(dashboardId, draft),
    enabled: open,
  })
  const { data: flow } = useQuery({
    queryKey: ['dashboardFlow', dashboardId, draft],
    queryFn: () => getDashboardFlow(dashboardId, draft),
    enabled: open,
  })

  const [pickedOwner, setPickedOwner] = useState<OwnerRef | null>(null)
  const [people, setPeople] = useState<string[]>([])
  const [teams, setTeams] = useState<string[]>([])
  useEffect(() => {
    if (!open) return
    setPickedOwner(owner?.owner ? { kind: owner.owner.kind, id: owner.owner.id } : null)
  }, [open, owner])
  useEffect(() => {
    if (!open || !flow) return
    const step = flow.is_default ? null : flow.steps[0]
    setPeople(step?.approver_ids ?? [])
    setTeams(step?.group_ids ?? [])
  }, [open, flow])

  const save = useMutation({
    mutationFn: async () => {
      await putDashboardOwner(dashboardId, pickedOwner, draft)
      const steps =
        people.length || teams.length
          ? [{ name: 'Approval', rule: 'any' as const, approver_ids: people, group_ids: teams }]
          : []
      await putDashboardFlow(dashboardId, steps, draft)
    },
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['dashboardOwner', dashboardId] })
      queryClient.invalidateQueries({ queryKey: ['dashboardFlow', dashboardId] })
      onSaved()
      onOpenChange(false)
      toast.success('Saved in your draft; it takes effect once approved')
    },
    onError: (e: Error) => toast.error(e.message),
  })

  const ownerName = (() => {
    if (!pickedOwner) return 'Nobody yet'
    const list = pickedOwner.kind === 'group' ? groups : users
    return list.find((x) => x.id === pickedOwner.id)?.name ?? owner?.owner?.name ?? '…'
  })()
  const toggle = (list: string[], set: (l: string[]) => void, id: string) =>
    set(list.includes(id) ? list.filter((x) => x !== id) : [...list, id])
  const readOnly = !draft
  const multiStep = flow && flow.steps.length > 1

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="max-w-md">
        <DialogHeader>
          <DialogTitle>Owner and approvers</DialogTitle>
          <DialogDescription>
            {readOnly
              ? 'Open a draft of this dashboard to change these. Changes to them are approved by the current approvers.'
              : 'These change once your draft is approved, by the current approvers.'}
          </DialogDescription>
        </DialogHeader>

        <div className="space-y-4 py-1 text-sm">
          <div className="space-y-1">
            <div className="font-medium">Owner</div>
            {readOnly ? (
              <div>{owner?.owner?.name ?? 'Nobody yet'}</div>
            ) : (
              <OwnerPicker value={pickedOwner} onPick={setPickedOwner} clearLabel="Nobody">
                <Button variant="outline" size="sm" className="justify-between w-full">
                  {ownerName}
                  <ChevronDown className="h-4 w-4 opacity-60" />
                </Button>
              </OwnerPicker>
            )}
          </div>

          <div className="space-y-1">
            <div className="font-medium">Who approves changes</div>
            {multiStep && (
              <p className="text-xs text-muted-foreground">
                This dashboard has {flow.steps.length} steps; saving here replaces them with one.
              </p>
            )}
            {readOnly ? (
              <ul className="space-y-1">
                {flow?.steps.map((s, i) => (
                  <li key={i}>
                    {flow.steps.length > 1 && `${s.name}: `}
                    {flow.is_default
                      ? 'Any approver'
                      : [...s.groups.map((g) => g.name), ...s.approvers.map((p) => p.name)]
                          .filter((v, j, a) => a.indexOf(v) === j)
                          .join(', ')}
                  </li>
                ))}
              </ul>
            ) : (
              <>
                <p className="text-xs text-muted-foreground">
                  Anyone picked can approve. Pick nobody for any approver.
                </p>
                <div className="flex flex-wrap gap-1.5 pt-1">
                  {groups.map((g) => (
                    <Chip
                      key={g.id}
                      on={teams.includes(g.id)}
                      onClick={() => toggle(teams, setTeams, g.id)}
                    >
                      <Users className="h-3 w-3" />
                      {g.name}
                    </Chip>
                  ))}
                  {users.map((u) => (
                    <Chip
                      key={u.id}
                      on={people.includes(u.id)}
                      onClick={() => toggle(people, setPeople, u.id)}
                    >
                      <UserIcon className="h-3 w-3" />
                      {u.name}
                    </Chip>
                  ))}
                </div>
              </>
            )}
          </div>
        </div>

        <DialogFooter>
          <Button variant="outline" onClick={() => onOpenChange(false)}>
            {readOnly ? 'Close' : 'Cancel'}
          </Button>
          {!readOnly && (
            <Button onClick={() => save.mutate()} disabled={save.isPending}>
              Save to draft
            </Button>
          )}
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}

function Chip({
  on,
  onClick,
  children,
}: {
  on: boolean
  onClick: () => void
  children: React.ReactNode
}) {
  return (
    <button
      type="button"
      aria-pressed={on}
      onClick={onClick}
      className={cn(
        'inline-flex items-center gap-1 rounded-full border px-2.5 py-1 text-xs',
        on ? 'bg-primary text-primary-foreground border-primary' : 'hover:bg-accent'
      )}
    >
      {children}
    </button>
  )
}
