import { useState } from 'react'
import { Link } from 'react-router-dom'
import { useMutation, useQueryClient } from '@tanstack/react-query'
import { toast } from 'sonner'
import { Eye, FileClock, PencilLine, Send, Trash2, Undo2 } from 'lucide-react'
import { discardDesignDraft, submitDesignDraft } from '@/api/client'
import type { DraftInfo, OpenDraftInfo } from '@/api/types'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { Textarea } from '@/components/ui/textarea'
import { useCurrentUser } from '@/lib/actor'

function changesText(n: number) {
  return n === 1 ? '1 change' : `${n} changes`
}

/**
 * The strip above a dashboard that says how changes reach it: live (with an
 * "Edit" button, or who else is editing), or the person's draft with Submit,
 * Discard and Back.
 */
export function DraftBar({
  what,
  draft,
  openDraft,
  onEdit,
  editing,
  onLeave,
  invalidate,
  draftNote,
}: {
  /** "dashboard" */
  what: string
  /** The draft on screen (draft view) */
  draft?: DraftInfo
  /** Someone's open draft (live view) */
  openDraft?: OpenDraftInfo
  /** Open or resume the person's draft */
  onEdit: () => void
  editing: boolean
  /** Back to the live view */
  onLeave: () => void
  invalidate: () => void
  /** Extra line under the draft strip (e.g. what the page still shows live) */
  draftNote?: string
}) {
  const me = useCurrentUser()
  const queryClient = useQueryClient()
  const [submitting, setSubmitting] = useState(false)
  const [note, setNote] = useState('')

  const submit = useMutation({
    mutationFn: () => submitDesignDraft(draft!.id, note.trim() || undefined),
    onSuccess: (d) => {
      setSubmitting(false)
      setNote('')
      invalidate()
      queryClient.invalidateQueries({ queryKey: ['my-work'] })
      toast.success(
        d.waiting_on.length
          ? `Sent for approval: waiting on ${d.waiting_on.join(', ')}`
          : 'Sent for approval'
      )
    },
    onError: (e: Error) => toast.error(e.message),
  })
  const discard = useMutation({
    mutationFn: () => discardDesignDraft(draft!.id),
    onSuccess: () => {
      onLeave()
      invalidate()
      toast.success('Draft discarded; nothing changed')
    },
    onError: (e: Error) => toast.error(e.message),
  })

  // Live view
  if (!draft) {
    const mine = openDraft && openDraft.author_id === me?.id
    return (
      <div className="flex items-center gap-3 rounded-lg border bg-muted/40 px-3 py-2 text-sm">
        <FileClock className="h-4 w-4 text-muted-foreground shrink-0" />
        {!openDraft && (
          <span className="text-muted-foreground">
            Changes to this {what} go through approval before anyone sees them.
          </span>
        )}
        {openDraft && mine && (
          <span>
            You have a draft of this {what}
            {openDraft.state === 'in_review' ? ' waiting on review' : ''}.
          </span>
        )}
        {openDraft && !mine && (
          <span>
            <strong>{openDraft.author}</strong>{' '}
            {openDraft.state === 'in_review'
              ? `has changes to this ${what} waiting on review.`
              : `is editing a draft of this ${what}.`}
          </span>
        )}
        <div className="ml-auto flex gap-2">
          {openDraft?.state === 'in_review' && (
            <Button size="sm" variant="outline" asChild>
              <Link to={`/design-reviews/${openDraft.id}`}>
                <Eye className="h-4 w-4 mr-1" />
                See the review
              </Link>
            </Button>
          )}
          {(!openDraft || (mine && openDraft.state === 'draft')) && (
            <Button size="sm" onClick={onEdit} disabled={editing}>
              <PencilLine className="h-4 w-4 mr-1" />
              {mine ? 'Open my draft' : `Edit ${what}`}
            </Button>
          )}
        </div>
      </div>
    )
  }

  // Draft view
  const mine = draft.author_id === me?.id
  return (
    <>
      <div className="rounded-lg border border-primary/40 bg-primary/5 px-3 py-2 text-sm space-y-1">
        <div className="flex items-center gap-3">
          <PencilLine className="h-4 w-4 text-primary shrink-0" />
          <span>
            <strong>{mine ? 'Your draft' : `${draft.author}'s draft`}</strong>
            {' · '}
            {draft.state === 'in_review'
              ? `${changesText(draft.changes)}, waiting on review`
              : draft.changes
                ? `${changesText(draft.changes)} not yet live`
                : 'no changes yet'}
          </span>
          <div className="ml-auto flex gap-2">
            {draft.state === 'in_review' && (
              <Button size="sm" variant="outline" asChild>
                <Link to={`/design-reviews/${draft.id}`}>
                  <Eye className="h-4 w-4 mr-1" />
                  See the review
                </Link>
              </Button>
            )}
            {draft.state === 'draft' && draft.changes > 0 && (
              <Button size="sm" variant="ghost" asChild>
                <Link to={`/design-reviews/${draft.id}`}>
                  <Eye className="h-4 w-4 mr-1" />
                  See changes
                </Link>
              </Button>
            )}
            {mine && draft.state === 'draft' && (
              <>
                <Button
                  size="sm"
                  variant="ghost"
                  onClick={() => {
                    if (window.confirm('Discard this draft? None of its changes go live.'))
                      discard.mutate()
                  }}
                  disabled={discard.isPending}
                >
                  <Trash2 className="h-4 w-4 mr-1" />
                  Discard
                </Button>
                <Button
                  size="sm"
                  onClick={() => setSubmitting(true)}
                  disabled={draft.changes === 0}
                >
                  <Send className="h-4 w-4 mr-1" />
                  Submit for approval
                </Button>
              </>
            )}
            <Button size="sm" variant="outline" onClick={onLeave}>
              <Undo2 className="h-4 w-4 mr-1" />
              Live view
            </Button>
          </div>
        </div>
        {draftNote && <div className="pl-7 text-xs text-muted-foreground">{draftNote}</div>}
        {draft.state === 'draft' && draft.reject_comment && (
          <div className="pl-7 text-destructive">
            Rejected by {draft.rejected_by}: “{draft.reject_comment}”
          </div>
        )}
      </div>

      <Dialog open={submitting} onOpenChange={setSubmitting}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>Submit for approval</DialogTitle>
            <DialogDescription>
              {changesText(draft.changes)} go to the {what}'s approvers. Nothing changes for anyone
              else until they approve.
            </DialogDescription>
          </DialogHeader>
          <Textarea
            value={note}
            onChange={(e) => setNote(e.target.value)}
            placeholder="What changed and why (optional)"
            rows={3}
          />
          <DialogFooter>
            <Button variant="outline" onClick={() => setSubmitting(false)}>
              Cancel
            </Button>
            <Button onClick={() => submit.mutate()} disabled={submit.isPending}>
              Submit
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </>
  )
}
