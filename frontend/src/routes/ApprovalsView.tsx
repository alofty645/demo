import { useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { useNavigate } from 'react-router-dom'
import { Check, Inbox, X } from 'lucide-react'
import { listApprovals } from '@/api/client'
import type { PendingApproval } from '@/api/types'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { ScrollArea } from '@/components/ui/scroll-area'
import { TextConfirmDialog } from '@/components/dialogs/ApprovalDialogs'
import { useApprove, useReject } from '@/lib/approvalActions'
import { useCurrentUser } from '@/lib/actor'
import { relativeTime } from '@/lib/editConflict'

/** Inbox of records waiting for approval. Everyone sees it; only approvers can decide. */
export function ApprovalsView() {
  const navigate = useNavigate()
  const currentUser = useCurrentUser()
  const isApprover = currentUser?.role === 'Approver'
  const [rejecting, setRejecting] = useState<PendingApproval | null>(null)

  const { data: pending = [], isLoading } = useQuery({
    queryKey: ['approvals'],
    queryFn: listApprovals,
  })
  const approve = useApprove()
  const reject = useReject(() => setRejecting(null))
  const busy = approve.isPending || reject.isPending

  return (
    <div className="h-full flex flex-col">
      <div className="p-4 border-b flex items-center gap-3">
        <Inbox className="h-5 w-5" />
        <h2 className="text-xl font-semibold">Approvals</h2>
        <span className="text-sm text-muted-foreground">
          {pending.length} waiting{pending.length > 0 ? ', oldest first' : ''}
        </span>
        {currentUser && !isApprover && (
          <span className="ml-auto text-sm text-muted-foreground">
            You're acting as {currentUser.name} ({currentUser.role}). Switch to an approver to
            decide.
          </span>
        )}
      </div>

      <ScrollArea className="flex-1">
        <table className="w-full text-sm">
          <thead className="sticky top-0 bg-card border-b text-left text-xs text-muted-foreground">
            <tr>
              <th className="px-4 py-2 font-medium">Record</th>
              <th className="px-4 py-2 font-medium">Table</th>
              <th className="px-4 py-2 font-medium">Submitted by</th>
              <th className="px-4 py-2 font-medium">Note</th>
              <th className="px-4 py-2 font-medium">Waiting</th>
              <th className="px-4 py-2 font-medium w-56" />
            </tr>
          </thead>
          <tbody>
            {pending.map((p) => {
              const own = !!currentUser && p.submitted_by_id === currentUser.id
              return (
                <tr
                  key={p.item.id}
                  className="border-b hover:bg-accent/50 cursor-pointer align-top"
                  onClick={() => navigate(`/t/${p.type_slug}?item=${p.item.id}`)}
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
                    {isApprover && !own && (
                      <div className="flex gap-2 justify-end">
                        <Button size="sm" onClick={() => approve.mutate(p.item.id)} disabled={busy}>
                          <Check className="h-4 w-4" />
                          Approve
                        </Button>
                        <Button
                          size="sm"
                          variant="outline"
                          onClick={() => setRejecting(p)}
                          disabled={busy}
                        >
                          <X className="h-4 w-4" />
                          Reject
                        </Button>
                      </div>
                    )}
                    {isApprover && own && (
                      <p className="text-xs text-muted-foreground text-right">
                        Your submission: another approver decides
                      </p>
                    )}
                  </td>
                </tr>
              )
            })}
          </tbody>
        </table>
        {isLoading && <p className="p-6 text-center text-muted-foreground">Loading…</p>}
        {!isLoading && pending.length === 0 && (
          <p className="p-6 text-center text-muted-foreground">Nothing is waiting for approval.</p>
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
