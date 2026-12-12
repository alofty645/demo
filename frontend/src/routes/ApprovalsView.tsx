import { useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { useNavigate } from 'react-router-dom'
import { Check, GitCompare, Inbox, Workflow, X } from 'lucide-react'
import { listApprovals } from '@/api/client'
import type { PendingApproval } from '@/api/types'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { ScrollArea } from '@/components/ui/scroll-area'
import { TextConfirmDialog } from '@/components/dialogs/ApprovalDialogs'
import { StepDots } from '@/components/approvals/FlowSteps'
import { joinNames } from '@/lib/approvals'
import { useApprove, useReject } from '@/lib/approvalActions'
import { useCurrentUser } from '@/lib/actor'
import { relativeTime } from '@/lib/editConflict'
import { cn } from '@/lib/utils'

/**
 * Inbox of records waiting for approval. "Waiting on me" holds what the acting
 * user can decide now; "All in review" shows every record and whose turn it is.
 */
export function ApprovalsView() {
  const navigate = useNavigate()
  const currentUser = useCurrentUser()
  const [rejecting, setRejecting] = useState<PendingApproval | null>(null)
  const [tab, setTab] = useState<'mine' | 'all' | null>(null)

  const { data: pending = [], isLoading } = useQuery({
    queryKey: ['approvals'],
    queryFn: listApprovals,
  })
  const approve = useApprove()
  const reject = useReject(() => setRejecting(null))
  const busy = approve.isPending || reject.isPending

  const mine = pending.filter((p) => p.can_decide)
  // Open on "Waiting on me" when there is something to decide
  const shownTab = tab ?? (mine.length > 0 ? 'mine' : 'all')
  const rows = shownTab === 'mine' ? mine : pending

  return (
    <div className="h-full flex flex-col">
      <div className="p-4 border-b flex items-center gap-3">
        <Inbox className="h-5 w-5" />
        <h2 className="text-xl font-semibold">Approvals</h2>
        <div className="flex rounded-md border p-0.5 text-sm" role="tablist">
          {(
            [
              ['mine', `Waiting on me (${mine.length})`],
              ['all', `All in review (${pending.length})`],
            ] as const
          ).map(([key, label]) => (
            <button
              key={key}
              role="tab"
              aria-selected={shownTab === key}
              onClick={() => setTab(key)}
              className={cn(
                'px-3 py-1 rounded',
                shownTab === key ? 'bg-accent text-accent-foreground' : 'text-muted-foreground'
              )}
            >
              {label}
            </button>
          ))}
        </div>
        <Button
          variant="outline"
          size="sm"
          className="ml-auto"
          onClick={() => navigate('/approvals/flows')}
        >
          <Workflow className="h-4 w-4" />
          Approval flows
        </Button>
      </div>

      <ScrollArea className="flex-1">
        <table className="w-full text-sm">
          <thead className="sticky top-0 bg-card border-b text-left text-xs text-muted-foreground">
            <tr>
              <th className="px-4 py-2 font-medium">Record</th>
              <th className="px-4 py-2 font-medium">Table</th>
              <th className="px-4 py-2 font-medium">Step</th>
              <th className="px-4 py-2 font-medium">Submitted by</th>
              <th className="px-4 py-2 font-medium">Note</th>
              <th className="px-4 py-2 font-medium">Waiting</th>
              <th className="px-4 py-2 font-medium w-72" />
            </tr>
          </thead>
          <tbody>
            {rows.map((p) => {
              const review = () => navigate(`/approvals/review/${p.item.id}`)
              return (
                <tr
                  key={p.item.id}
                  className="border-b hover:bg-accent/50 cursor-pointer align-top"
                  onClick={review}
                >
                  <td className="px-4 py-2">
                    <div className="flex items-center gap-1.5">
                      <span className="font-mono">{p.item.item_code}</span>
                      <Badge variant="outline" className="text-xs">
                        Rev {p.item.revision}
                      </Badge>
                    </div>
                    <div className="text-xs text-muted-foreground">{p.item.label}</div>
                  </td>
                  <td className="px-4 py-2">{p.type_name}</td>
                  <td className="px-4 py-2">
                    <div className="flex items-center gap-2">
                      {p.step_count > 1 && <StepDots number={p.step_number} count={p.step_count} />}
                      <span>{p.step_name}</span>
                    </div>
                    <div className="text-xs text-muted-foreground">
                      {p.can_decide ? 'Your turn' : `Waiting on ${joinNames(p.waiting_on, 'or')}`}
                    </div>
                  </td>
                  <td className="px-4 py-2">{p.submitted_by}</td>
                  <td className="px-4 py-2 max-w-sm">
                    {p.note ? (
                      <span className="italic">“{p.note}”</span>
                    ) : (
                      <span className="text-muted-foreground">—</span>
                    )}
                  </td>
                  <td className="px-4 py-2 whitespace-nowrap">{relativeTime(p.submitted_at)}</td>
                  <td className="px-4 py-2" onClick={(e) => e.stopPropagation()}>
                    <div className="flex gap-2 justify-end">
                      <Button size="sm" variant="outline" onClick={review}>
                        <GitCompare className="h-4 w-4" />
                        Review
                      </Button>
                      {p.can_decide && (
                        <>
                          <Button
                            size="sm"
                            onClick={() => approve.mutate({ id: p.item.id })}
                            disabled={busy}
                          >
                            <Check className="h-4 w-4" />
                            Approve
                          </Button>
                          <Button
                            size="sm"
                            variant="outline"
                            onClick={() => setRejecting(p)}
                            disabled={busy}
                            aria-label="Reject"
                          >
                            <X className="h-4 w-4" />
                          </Button>
                        </>
                      )}
                    </div>
                  </td>
                </tr>
              )
            })}
          </tbody>
        </table>
        {isLoading && <p className="p-6 text-center text-muted-foreground">Loading…</p>}
        {!isLoading && rows.length === 0 && (
          <p className="p-6 text-center text-muted-foreground">
            {shownTab === 'mine' && pending.length > 0
              ? `Nothing is waiting on ${currentUser?.name ?? 'you'}. ${pending.length} ${
                  pending.length === 1 ? 'record is' : 'records are'
                } in review with someone else.`
              : 'Nothing is waiting for approval.'}
          </p>
        )}
      </ScrollArea>

      <TextConfirmDialog
        open={rejecting !== null}
        onOpenChange={(open) => !open && setRejecting(null)}
        title={`Reject ${rejecting?.item.item_code} Rev ${rejecting?.item.revision}?`}
        description="It goes back to Draft so the engineer can fix it. Your reason is kept in the activity log."
        label="Reason"
        placeholder="What needs to change"
        required
        confirmLabel="Reject"
        busy={reject.isPending}
        onConfirm={(comment) => rejecting && reject.mutate({ id: rejecting.item.id, comment })}
      />
    </div>
  )
}
