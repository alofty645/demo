import { useState } from 'react'
import { useMutation, useQueryClient } from '@tanstack/react-query'
import { toast } from 'sonner'
import { approveItem, rejectItem, submitItem } from '@/api/client'
import type { HydratedItem } from '@/api/types'
import { Button } from '@/components/ui/button'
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

/** Refresh everything a lifecycle change can affect. */
function useInvalidateAfterDecision() {
  const queryClient = useQueryClient()
  return () => {
    for (const key of ['item', 'items', 'itemGraph', 'itemAudit', 'itemTypes', 'approvals', 'activity']) {
      queryClient.invalidateQueries({ queryKey: [key] })
    }
  }
}

/** Show the server's 403/409 message verbatim; it already says what to do. */
function showRefusal(title: string) {
  return (error: Error) => toast.error(title, { description: error.message })
}

export function useSubmitForApproval(onDone?: () => void) {
  const invalidate = useInvalidateAfterDecision()
  return useMutation({
    mutationFn: ({ id, note }: { id: string; note?: string }) => submitItem(id, note),
    onSuccess: (item: HydratedItem) => {
      invalidate()
      toast.success(`${item.item_code} Rev ${item.revision} submitted for approval`)
      onDone?.()
    },
    onError: (error: Error) => {
      invalidate()
      showRefusal("Couldn't submit")(error)
    },
  })
}

export function useApprove(onDone?: () => void) {
  const invalidate = useInvalidateAfterDecision()
  return useMutation({
    mutationFn: (id: string) => approveItem(id),
    onSuccess: (item: HydratedItem) => {
      invalidate()
      toast.success(`${item.item_code} Rev ${item.revision} approved and released`)
      onDone?.()
    },
    onError: (error: Error) => {
      invalidate()
      showRefusal("Couldn't approve")(error)
    },
  })
}

export function useReject(onDone?: () => void) {
  const invalidate = useInvalidateAfterDecision()
  return useMutation({
    mutationFn: ({ id, comment }: { id: string; comment: string }) => rejectItem(id, comment),
    onSuccess: (item: HydratedItem) => {
      invalidate()
      toast.success(`${item.item_code} Rev ${item.revision} sent back to Draft`)
      onDone?.()
    },
    onError: (error: Error) => {
      invalidate()
      showRefusal("Couldn't reject")(error)
    },
  })
}

interface TextDialogProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  title: string
  description: string
  label: string
  placeholder: string
  required: boolean
  confirmLabel: string
  busy: boolean
  onConfirm: (text: string) => void
}

/** Confirm dialog with a note (submit, optional) or reason (reject, required). */
export function TextConfirmDialog({
  open,
  onOpenChange,
  title,
  description,
  label,
  placeholder,
  required,
  confirmLabel,
  busy,
  onConfirm,
}: TextDialogProps) {
  const [text, setText] = useState('')
  const empty = text.trim().length === 0
  return (
    <Dialog
      open={open}
      onOpenChange={(o) => {
        if (busy) return
        if (!o) setText('')
        onOpenChange(o)
      }}
    >
      <DialogContent>
        <DialogHeader>
          <DialogTitle>{title}</DialogTitle>
          <DialogDescription>{description}</DialogDescription>
        </DialogHeader>
        <div className="space-y-2">
          <Label htmlFor="decision-text">
            {label}
            {!required && <span className="text-muted-foreground font-normal"> (optional)</span>}
          </Label>
          <Textarea
            id="decision-text"
            value={text}
            placeholder={placeholder}
            onChange={(e) => setText(e.target.value)}
            autoFocus
          />
        </div>
        <DialogFooter>
          <Button variant="outline" onClick={() => onOpenChange(false)} disabled={busy}>
            Cancel
          </Button>
          <Button
            onClick={() => {
              onConfirm(text.trim())
              setText('')
            }}
            disabled={busy || (required && empty)}
          >
            {busy ? 'Working...' : confirmLabel}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
