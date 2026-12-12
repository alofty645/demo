import { Check, Circle, CircleDot, X } from 'lucide-react'
import type { ApprovalRequestView, ApprovalStepView } from '@/api/types'
import { approversText } from '@/lib/approvals'
import { relativeTime } from '@/lib/editConflict'
import { formatDate, cn } from '@/lib/utils'

function StepIcon({ status }: { status: ApprovalStepView['status'] }) {
  const base = 'h-6 w-6 rounded-full flex items-center justify-center shrink-0 border'
  switch (status) {
    case 'approved':
      return (
        <span className={cn(base, 'bg-success/20 border-success text-success')}>
          <Check className="h-3.5 w-3.5" />
        </span>
      )
    case 'rejected':
      return (
        <span className={cn(base, 'bg-destructive/30 border-destructive text-destructive')}>
          <X className="h-3.5 w-3.5" />
        </span>
      )
    case 'current':
      return (
        <span className={cn(base, 'bg-warning/20 border-warning text-warning')}>
          <CircleDot className="h-3.5 w-3.5" />
        </span>
      )
    default:
      return (
        <span className={cn(base, 'border-muted-foreground/40 text-muted-foreground')}>
          <Circle className="h-3 w-3" />
        </span>
      )
  }
}

const STATUS_TEXT: Record<ApprovalStepView['status'], string> = {
  approved: 'Approved',
  current: 'Waiting',
  rejected: 'Rejected',
  waiting: 'Not yet',
  not_reached: 'Not reached',
}

/** A request's steps top to bottom: who decides each, who did, and what they said. */
export function FlowSteps({ request }: { request: ApprovalRequestView }) {
  return (
    <ol className="space-y-0">
      <li className="flex gap-3">
        <div className="flex flex-col items-center">
          <span className="h-6 w-6 rounded-full flex items-center justify-center shrink-0 border bg-info/20 border-info text-info">
            <Check className="h-3.5 w-3.5" />
          </span>
          <span className="w-px flex-1 bg-border my-1" />
        </div>
        <div className="pb-4 text-sm min-w-0">
          <p className="font-medium">Submitted by {request.submitted_by}</p>
          <p className="text-xs text-muted-foreground" title={formatDate(request.submitted_at)}>
            {relativeTime(request.submitted_at)}
          </p>
          {request.note && <p className="mt-1 italic">“{request.note}”</p>}
        </div>
      </li>
      {request.steps.map((step, i) => (
        <li key={i} className="flex gap-3">
          <div className="flex flex-col items-center">
            <StepIcon status={step.status} />
            {i < request.steps.length - 1 && <span className="w-px flex-1 bg-border my-1" />}
          </div>
          <div className="pb-4 text-sm min-w-0 flex-1">
            <div className="flex items-baseline gap-2">
              <p className="font-medium">
                {request.steps.length > 1 && (
                  <span className="text-muted-foreground font-normal">Step {i + 1} · </span>
                )}
                {step.name}
              </p>
              <span
                className={cn(
                  'text-xs',
                  step.status === 'approved' && 'text-success',
                  step.status === 'rejected' && 'text-destructive',
                  step.status === 'current' && 'text-warning',
                  (step.status === 'waiting' || step.status === 'not_reached') &&
                    'text-muted-foreground'
                )}
              >
                {STATUS_TEXT[step.status]}
              </span>
            </div>
            <p className="text-xs text-muted-foreground">{approversText(step)}</p>
            {step.decisions.map((d) => (
              <div key={`${d.user_id}-${d.decided_at}`} className="mt-1.5">
                <p>
                  <span className={d.decision === 'approve' ? 'text-success' : 'text-destructive'}>
                    {d.decision === 'approve' ? 'Approved' : 'Rejected'}
                  </span>{' '}
                  by {d.user_name}{' '}
                  <span className="text-xs text-muted-foreground" title={formatDate(d.decided_at)}>
                    {relativeTime(d.decided_at)}
                  </span>
                </p>
                {d.comment && <p className="italic">“{d.comment}”</p>}
              </div>
            ))}
          </div>
        </li>
      ))}
    </ol>
  )
}

/** Compact "● ● ○" progress for list rows. */
export function StepDots({ number, count }: { number: number; count: number }) {
  return (
    <span className="inline-flex items-center gap-1" aria-label={`Step ${number} of ${count}`}>
      {Array.from({ length: count }, (_, i) => (
        <span
          key={i}
          className={cn(
            'h-2 w-2 rounded-full',
            i < number - 1 && 'bg-success',
            i === number - 1 && 'bg-warning',
            i > number - 1 && 'bg-muted-foreground/30'
          )}
        />
      ))}
    </span>
  )
}
