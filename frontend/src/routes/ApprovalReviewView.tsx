import { useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { useNavigate, useParams } from 'react-router-dom'
import { ArrowLeft, Check, ExternalLink, GitCompare, Paperclip, X } from 'lucide-react'
import { getItemApproval } from '@/api/client'
import type { ApprovalRequestView } from '@/api/types'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Label } from '@/components/ui/label'
import { ScrollArea } from '@/components/ui/scroll-area'
import { Textarea } from '@/components/ui/textarea'
import { LifecycleBadge } from '@/components/LifecycleBadge'
import { DiffView } from '@/components/approvals/DiffView'
import { AttachmentsPanel } from '@/components/attachments/AttachmentsPanel'
import { FlowSteps } from '@/components/approvals/FlowSteps'
import { useApprove, useReject } from '@/lib/approvalActions'
import { relativeTime } from '@/lib/editConflict'

const REQUEST_STATUS: Record<ApprovalRequestView['status'], string> = {
  pending: 'In progress',
  approved: 'Approved',
  rejected: 'Rejected',
}

/**
 * Review one record waiting for approval: what changed since the previous
 * revision as a diff, where it is in its flow, and Approve / Reject.
 */
export function ApprovalReviewView() {
  const { itemId } = useParams<{ itemId: string }>()
  const navigate = useNavigate()
  const [comment, setComment] = useState('')
  const [showRejectHint, setShowRejectHint] = useState(false)

  const { data, isLoading, error } = useQuery({
    queryKey: ['itemApproval', itemId],
    queryFn: () => getItemApproval(itemId!),
    enabled: !!itemId,
  })
  const done = () => {
    setComment('')
    setShowRejectHint(false)
  }
  const approve = useApprove(done)
  const reject = useReject(done)
  const busy = approve.isPending || reject.isPending

  if (isLoading) return <p className="p-6 text-muted-foreground">Loading…</p>
  if (error || !data) {
    return (
      <p className="p-6 text-muted-foreground">
        Couldn't load this approval{error ? `: ${(error as Error).message}` : ''}.
      </p>
    )
  }

  const [latest, ...earlier] = data.requests
  const open = latest?.status === 'pending' && data.item.lifecycle_state === 'InReview'
  const currentStep = open ? latest.steps[latest.current_step] : undefined

  const onReject = () => {
    if (!comment.trim()) {
      setShowRejectHint(true)
      return
    }
    reject.mutate({ id: data.item.id, comment: comment.trim() })
  }

  return (
    <div className="h-full flex flex-col">
      <div className="p-4 border-b flex flex-wrap items-center gap-3">
        <Button variant="ghost" size="sm" onClick={() => navigate('/approvals')}>
          <ArrowLeft className="h-4 w-4" />
          Approvals
        </Button>
        <div className="flex items-center gap-2 min-w-0">
          <h2 className="text-xl font-semibold font-mono">{data.item.item_code}</h2>
          <Badge variant="outline">Rev {data.item.revision}</Badge>
          <LifecycleBadge state={data.item.lifecycle_state} />
          <span className="text-muted-foreground truncate">{data.item.label}</span>
        </div>
        <span className="text-sm text-muted-foreground">{data.type_name}</span>
        <Button
          variant="outline"
          size="sm"
          className="ml-auto"
          onClick={() => navigate(`/t/${data.type_slug}?view=table&item=${data.item.id}`)}
        >
          <ExternalLink className="h-4 w-4" />
          Open record
        </Button>
      </div>

      <div className="flex-1 overflow-hidden flex">
        {/* What changed */}
        <ScrollArea className="flex-1 min-w-0">
          <div className="p-4 space-y-3 max-w-4xl">
            <div className="flex items-center gap-2">
              <GitCompare className="h-4 w-4 text-muted-foreground" />
              <h3 className="font-medium">What changed</h3>
              <span className="text-sm text-muted-foreground">
                {data.diff.against
                  ? `compared with Rev ${data.diff.against.revision} (${
                      data.diff.against.lifecycle_state === 'InReview'
                        ? 'In Review'
                        : data.diff.against.lifecycle_state
                    })`
                  : 'first revision, every value is new'}
              </span>
            </div>
            <DiffView
              changes={data.diff.changes}
              against={data.diff.against}
              current={data.item}
              columnCount={data.diff.column_count}
            />
            <div className="flex items-center gap-2 pt-4">
              <Paperclip className="h-4 w-4 text-muted-foreground" />
              <h3 className="font-medium">Files on this revision</h3>
            </div>
            <div className="max-w-xl">
              <AttachmentsPanel itemId={data.item.id} editable={false} />
            </div>
          </div>
        </ScrollArea>

        {/* Flow and decision */}
        <aside className="w-96 border-l flex flex-col">
          <ScrollArea className="flex-1">
            <div className="p-4 space-y-4">
              {latest ? (
                <>
                  <div className="flex items-center gap-2">
                    <h3 className="font-medium">Approval flow</h3>
                    <Badge
                      variant={
                        latest.status === 'approved'
                          ? 'success'
                          : latest.status === 'rejected'
                            ? 'destructive'
                            : 'warning'
                      }
                      className="text-xs"
                    >
                      {REQUEST_STATUS[latest.status]}
                    </Badge>
                  </div>
                  <FlowSteps request={latest} />
                </>
              ) : (
                <p className="text-sm text-muted-foreground">
                  This revision has not been submitted for approval.
                </p>
              )}

              {open && (
                <div className="rounded-md border p-3 space-y-3 bg-card">
                  {data.can_decide ? (
                    <>
                      <p className="text-sm font-medium">
                        Your decision{currentStep ? `: ${currentStep.name}` : ''}
                      </p>
                      <div className="space-y-1">
                        <Label htmlFor="decision-comment" className="text-xs">
                          Comment{' '}
                          <span className="text-muted-foreground font-normal">
                            (optional to approve, needed to reject)
                          </span>
                        </Label>
                        <Textarea
                          id="decision-comment"
                          value={comment}
                          placeholder="What you checked, or what needs to change"
                          onChange={(e) => {
                            setComment(e.target.value)
                            setShowRejectHint(false)
                          }}
                        />
                        {showRejectHint && (
                          <p className="text-xs text-destructive">
                            Say why it is rejected so the engineer knows what to fix.
                          </p>
                        )}
                      </div>
                      <div className="flex gap-2">
                        <Button
                          className="flex-1"
                          disabled={busy}
                          onClick={() =>
                            approve.mutate({ id: data.item.id, comment: comment.trim() })
                          }
                        >
                          <Check className="h-4 w-4" />
                          {latest.current_step + 1 < latest.steps.length
                            ? 'Approve step'
                            : 'Approve and release'}
                        </Button>
                        <Button
                          className="flex-1"
                          variant="outline"
                          disabled={busy}
                          onClick={onReject}
                        >
                          <X className="h-4 w-4" />
                          Reject
                        </Button>
                      </div>
                    </>
                  ) : (
                    <p className="text-sm text-muted-foreground">{data.decide_blocker}</p>
                  )}
                </div>
              )}

              {earlier.length > 0 && (
                <div className="space-y-2">
                  <h3 className="font-medium text-sm">Earlier submissions</h3>
                  {earlier.map((r) => (
                    <details key={r.id} className="rounded-md border p-2 text-sm">
                      <summary className="cursor-pointer">
                        {REQUEST_STATUS[r.status]}, submitted by {r.submitted_by}{' '}
                        {relativeTime(r.submitted_at)}
                      </summary>
                      <div className="pt-3">
                        <FlowSteps request={r} />
                      </div>
                    </details>
                  ))}
                </div>
              )}
            </div>
          </ScrollArea>
        </aside>
      </div>
    </div>
  )
}
