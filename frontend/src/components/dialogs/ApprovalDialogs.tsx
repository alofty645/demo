import { useState } from 'react'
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
