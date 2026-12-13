import { useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useNavigate } from 'react-router-dom'
import {
  ArrowDown,
  ArrowLeft,
  ArrowUp,
  ChevronRight,
  Pencil,
  Plus,
  Trash2,
  Workflow,
} from 'lucide-react'
import { toast } from 'sonner'
import {
  ApiRequestError,
  listApprovalFlows,
  listGroups,
  listUsers,
  openTableDraft,
  saveApprovalFlow,
} from '@/api/client'
import type { ApprovalFlow, ApprovalFlowStepInput, Group, User } from '@/api/types'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { ScrollArea } from '@/components/ui/scroll-area'
import { approversText } from '@/lib/approvals'
import { useCurrentUser } from '@/lib/actor'
import { authMode } from '@/lib/auth'
import { relativeTime } from '@/lib/editConflict'
import { tableIcon } from '@/lib/tableIcons'
import { cn } from '@/lib/utils'

const MAX_STEPS = 6

/** Every table's approval flow, and the builder to change one (approvers only). */
export function ApprovalFlowsView() {
  const navigate = useNavigate()
  const currentUser = useCurrentUser()
  const canEdit = currentUser?.role === 'Approver'
  const [editing, setEditing] = useState<string | null>(null)

  const { data: flows = [], isLoading } = useQuery({
    queryKey: ['approvalFlows'],
    queryFn: listApprovalFlows,
  })
  const { data: users = [] } = useQuery({ queryKey: ['users'], queryFn: listUsers })
  const { data: groups = [] } = useQuery({ queryKey: ['groups'], queryFn: listGroups })

  return (
    <div className="h-full flex flex-col">
      <div className="p-4 border-b flex items-center gap-3">
        <Button variant="ghost" size="sm" onClick={() => navigate('/approvals')}>
          <ArrowLeft className="h-4 w-4" />
          Approvals
        </Button>
        <Workflow className="h-5 w-5" />
        <h2 className="text-xl font-semibold">Approval flows</h2>
        <span className="text-sm text-muted-foreground">
          The steps a record goes through between Submit and Released, per table
        </span>
        {currentUser && !canEdit && (
          <span className="ml-auto text-sm text-muted-foreground">
            {authMode() === 'entra'
              ? `Signed in as ${currentUser.name} (${currentUser.role}). Only approvers can change flows.`
              : `Acting as ${currentUser.name} (${currentUser.role}). Switch to an approver to change flows.`}
          </span>
        )}
      </div>
      <ScrollArea className="flex-1">
        <div className="p-4 space-y-3 max-w-5xl">
          {isLoading && <p className="text-muted-foreground">Loading…</p>}
          {flows.map((flow) =>
            editing === flow.type_slug ? (
              <FlowEditor
                key={flow.type_slug}
                flow={flow}
                users={users}
                groups={groups}
                onDone={() => setEditing(null)}
              />
            ) : (
              <FlowCard
                key={flow.type_slug}
                flow={flow}
                canEdit={canEdit && editing === null}
                onEdit={() => setEditing(flow.type_slug)}
              />
            )
          )}
        </div>
      </ScrollArea>
    </div>
  )
}

function FlowCard({
  flow,
  canEdit,
  onEdit,
}: {
  flow: ApprovalFlow
  canEdit: boolean
  onEdit: () => void
}) {
  const Icon = tableIcon(flow.type_icon)
  return (
    <div className="rounded-lg border bg-card p-4 space-y-3">
      <div className="flex items-center gap-2">
        <Icon className="h-4 w-4" />
        <h3 className="font-medium">{flow.type_name}</h3>
        {flow.is_default ? (
          <Badge variant="secondary" className="text-xs">
            Default
          </Badge>
        ) : (
          <Badge variant="info" className="text-xs">
            {flow.steps.length} {flow.steps.length === 1 ? 'step' : 'steps'}
          </Badge>
        )}
        {flow.updated_by && flow.updated_at && (
          <span className="text-xs text-muted-foreground">
            Changed by {flow.updated_by} {relativeTime(flow.updated_at)}
          </span>
        )}
        {canEdit && (
          <Button variant="outline" size="sm" className="ml-auto" onClick={onEdit}>
            <Pencil className="h-3.5 w-3.5" />
            Edit flow
          </Button>
        )}
      </div>
      <div className="flex flex-wrap items-stretch gap-2">
        <Pill title="Submit" subtitle="Engineer" muted />
        {flow.steps.map((step, i) => (
          <div key={i} className="flex items-center gap-2">
            <ChevronRight className="h-4 w-4 text-muted-foreground" />
            <Pill
              title={flow.steps.length > 1 ? `${i + 1}. ${step.name}` : step.name}
              subtitle={
                (step.groups.length > 0 ? `${step.groups.map((g) => g.name).join(', ')}: ` : '') +
                approversText({
                  ...step,
                  anyone_with_role: step.approver_ids.length === 0 && step.group_ids.length === 0,
                })
              }
            />
          </div>
        ))}
        <div className="flex items-center gap-2">
          <ChevronRight className="h-4 w-4 text-muted-foreground" />
          <Pill title="Released" subtitle="Locked, links pinned" muted />
        </div>
      </div>
      {flow.in_review > 0 && (
        <p className="text-xs text-muted-foreground">
          {flow.in_review} {flow.in_review === 1 ? 'record is' : 'records are'} in review now.
        </p>
      )}
    </div>
  )
}

function Pill({ title, subtitle, muted }: { title: string; subtitle: string; muted?: boolean }) {
  return (
    <div
      className={cn(
        'rounded-md border px-3 py-1.5 text-sm',
        muted ? 'bg-muted/40 text-muted-foreground' : 'bg-background'
      )}
    >
      <p className={cn('font-medium', muted && 'font-normal')}>{title}</p>
      <p className="text-xs text-muted-foreground">{subtitle}</p>
    </div>
  )
}

function FlowEditor({
  flow,
  users,
  groups,
  onDone,
}: {
  flow: ApprovalFlow
  users: User[]
  groups: Group[]
  onDone: () => void
}) {
  const queryClient = useQueryClient()
  const navigate = useNavigate()
  const [steps, setSteps] = useState<ApprovalFlowStepInput[]>(() =>
    flow.steps.map((s) => ({
      name: s.name,
      rule: s.rule,
      approver_ids: [...s.approver_ids],
      group_ids: [...s.group_ids],
    }))
  )
  const [errors, setErrors] = useState<Record<string, string>>({})
  const approverRole = users.filter((u) => u.role === 'Approver')

  const save = useMutation({
    // A flow is part of the table's design: the change goes into the
    // person's table design draft and is decided by the flow in force now
    mutationFn: async (next: ApprovalFlowStepInput[]) => {
      const draft = await openTableDraft(flow.type_slug)
      await saveApprovalFlow(flow.type_slug, next, draft.id)
      return draft
    },
    onSuccess: (draft) => {
      queryClient.invalidateQueries({ queryKey: ['approvalFlows'] })
      queryClient.invalidateQueries({ queryKey: ['itemType', flow.type_slug] })
      toast.success(`New ${flow.type_name} flow added to your table design draft`, {
        description: "It takes over once the table's current approvers approve it.",
        action: {
          label: 'Open draft',
          onClick: () => navigate(`/t/${flow.type_slug}?view=table&design=${draft.id}`),
        },
      })
      onDone()
    },
    onError: (error: Error) => {
      if (error instanceof ApiRequestError && error.details) {
        setErrors(error.details as Record<string, string>)
      }
      toast.error("Couldn't save the flow", { description: error.message })
    },
  })

  const update = (i: number, patch: Partial<ApprovalFlowStepInput>) => {
    setSteps((prev) => prev.map((s, j) => (j === i ? { ...s, ...patch } : s)))
    setErrors({})
  }
  const move = (i: number, by: number) => {
    setSteps((prev) => {
      const next = [...prev]
      const [step] = next.splice(i, 1)
      next.splice(i + by, 0, step)
      return next
    })
    setErrors({})
  }
  const toggleApprover = (i: number, userId: string) => {
    const step = steps[i]
    const ids = step.approver_ids.includes(userId)
      ? step.approver_ids.filter((id) => id !== userId)
      : [...step.approver_ids, userId]
    update(i, { approver_ids: ids, rule: canNeedAll(ids, step.group_ids) ? step.rule : 'any' })
  }
  const toggleGroup = (i: number, groupId: string) => {
    const step = steps[i]
    const ids = step.group_ids.includes(groupId)
      ? step.group_ids.filter((id) => id !== groupId)
      : [...step.group_ids, groupId]
    update(i, { group_ids: ids, rule: canNeedAll(step.approver_ids, ids) ? step.rule : 'any' })
  }

  return (
    <div className="rounded-lg border-2 border-info/50 bg-card p-4 space-y-4">
      <div className="flex items-center gap-2">
        <h3 className="font-medium">Edit {flow.type_name} approval flow</h3>
        <span className="text-xs text-muted-foreground">
          Steps run in order. A record is released when the last step approves; any rejection sends
          it back to Draft.
        </span>
      </div>

      <ol className="space-y-2">
        {steps.map((step, i) => (
          <li key={i} className="rounded-md border p-3 space-y-3 bg-background">
            <div className="flex items-center gap-2">
              <span className="h-6 w-6 rounded-full bg-muted text-xs flex items-center justify-center shrink-0">
                {i + 1}
              </span>
              <Input
                aria-label={`Step ${i + 1} name`}
                value={step.name}
                placeholder="Step name, e.g. Quality sign-off"
                onChange={(e) => update(i, { name: e.target.value })}
                className="max-w-xs h-8"
              />
              {errors[`steps.${i}.name`] && (
                <span className="text-xs text-destructive">{errors[`steps.${i}.name`]}</span>
              )}
              <div className="ml-auto flex gap-1">
                <Button
                  variant="ghost"
                  size="icon"
                  className="h-8 w-8"
                  aria-label="Move up"
                  disabled={i === 0}
                  onClick={() => move(i, -1)}
                >
                  <ArrowUp className="h-4 w-4" />
                </Button>
                <Button
                  variant="ghost"
                  size="icon"
                  className="h-8 w-8"
                  aria-label="Move down"
                  disabled={i === steps.length - 1}
                  onClick={() => move(i, 1)}
                >
                  <ArrowDown className="h-4 w-4" />
                </Button>
                <Button
                  variant="ghost"
                  size="icon"
                  className="h-8 w-8"
                  aria-label="Remove step"
                  onClick={() => {
                    setSteps((prev) => prev.filter((_, j) => j !== i))
                    setErrors({})
                  }}
                >
                  <Trash2 className="h-4 w-4" />
                </Button>
              </div>
            </div>

            <div className="pl-8 space-y-2">
              <p className="text-xs text-muted-foreground">Who approves</p>
              <div className="flex flex-wrap gap-1.5">
                {users.map((u) => {
                  const on = step.approver_ids.includes(u.id)
                  return (
                    <button
                      key={u.id}
                      type="button"
                      aria-pressed={on}
                      onClick={() => toggleApprover(i, u.id)}
                      className={cn(
                        'rounded-full border px-3 py-1 text-xs transition-colors',
                        on
                          ? 'bg-info/20 border-info text-foreground'
                          : 'text-muted-foreground hover:bg-accent/50'
                      )}
                    >
                      {u.name}
                      <span className="text-muted-foreground"> · {u.title}</span>
                    </button>
                  )
                })}
              </div>
              {groups.length > 0 && (
                <>
                  <p className="text-xs text-muted-foreground">Or groups (everyone in them)</p>
                  <div className="flex flex-wrap gap-1.5">
                    {groups.map((g) => {
                      const on = step.group_ids.includes(g.id)
                      return (
                        <button
                          key={g.id}
                          type="button"
                          aria-pressed={on}
                          onClick={() => toggleGroup(i, g.id)}
                          className={cn(
                            'rounded-full border px-3 py-1 text-xs transition-colors',
                            on
                              ? 'bg-info/20 border-info text-foreground'
                              : 'text-muted-foreground hover:bg-accent/50'
                          )}
                        >
                          {g.name}
                          <span className="text-muted-foreground">
                            {' '}
                            · {g.members.map((m) => m.name).join(', ') || 'nobody yet'}
                          </span>
                        </button>
                      )
                    })}
                  </div>
                </>
              )}
              {step.approver_ids.length === 0 && step.group_ids.length === 0 && (
                <p className="text-xs text-muted-foreground">
                  Nobody picked: anyone with the Approver role (
                  {approverRole.map((u) => u.name).join(', ')}) can decide.
                </p>
              )}
              {canNeedAll(step.approver_ids, step.group_ids) && (
                <div className="flex items-center gap-2 text-xs">
                  <span className="text-muted-foreground">Needs</span>
                  {(['any', 'all'] as const).map((rule) => (
                    <button
                      key={rule}
                      type="button"
                      aria-pressed={step.rule === rule}
                      onClick={() => update(i, { rule })}
                      className={cn(
                        'rounded-md border px-2 py-0.5',
                        step.rule === rule
                          ? 'bg-accent text-accent-foreground'
                          : 'text-muted-foreground hover:bg-accent/50'
                      )}
                    >
                      {rule === 'any' ? 'Any one of them' : 'All of them'}
                    </button>
                  ))}
                </div>
              )}
              {(errors[`steps.${i}.rule`] ||
                errors[`steps.${i}.approver_ids`] ||
                errors[`steps.${i}.group_ids`]) && (
                <p className="text-xs text-destructive">
                  {errors[`steps.${i}.rule`] ??
                    errors[`steps.${i}.approver_ids`] ??
                    errors[`steps.${i}.group_ids`]}
                </p>
              )}
              <p className="text-xs text-muted-foreground">
                The person who submitted a record never approves it, even if picked here.
              </p>
            </div>
          </li>
        ))}
      </ol>
      {steps.length === 0 && (
        <p className="text-sm text-muted-foreground">
          No steps: the table uses the default flow, one step that any approver can decide.
        </p>
      )}

      <div className="flex flex-wrap items-center gap-2">
        <Button
          variant="outline"
          size="sm"
          disabled={steps.length >= MAX_STEPS}
          onClick={() =>
            setSteps((prev) => [
              ...prev,
              { name: '', rule: 'any', approver_ids: [], group_ids: [] },
            ])
          }
        >
          <Plus className="h-4 w-4" />
          Add step
        </Button>
        {!flow.is_default && (
          <Button
            variant="ghost"
            size="sm"
            onClick={() => save.mutate([])}
            disabled={save.isPending}
          >
            Use the default flow
          </Button>
        )}
        <span className="ml-auto text-xs text-muted-foreground">
          {flow.in_review > 0 &&
            `The ${flow.in_review} ${flow.in_review === 1 ? 'record in review now keeps' : 'records in review now keep'} the flow they were submitted with.`}
        </span>
        <Button variant="outline" size="sm" onClick={onDone} disabled={save.isPending}>
          Cancel
        </Button>
        <Button size="sm" onClick={() => save.mutate(steps)} disabled={save.isPending}>
          {save.isPending ? 'Saving…' : 'Save flow'}
        </Button>
      </div>
    </div>
  )
}

/** "All of them" makes sense with two or more people, or any group. */
function canNeedAll(approverIds: string[], groupIds: string[]): boolean {
  return approverIds.length >= 2 || groupIds.length > 0
}
