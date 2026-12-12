import { useEffect, useState } from 'react'
import { ApiRequestError } from '@/api/client'
import type { ItemTypeWithFields } from '@/api/types'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { firstDetail } from '@/lib/links'

interface NewRecordDialogProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  itemType: ItemTypeWithFields
  /** Creates the record; rejects with the API error to show inline. */
  onCreate: (itemCode: string) => Promise<unknown>
}

/** Asks for the record's ID first, for tables that use the team's own numbers. */
export function NewRecordDialog({ open, onOpenChange, itemType, onCreate }: NewRecordDialogProps) {
  const [code, setCode] = useState('')
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)

  useEffect(() => {
    if (open) {
      setCode('')
      setError(null)
    }
  }, [open])

  const submit = async () => {
    if (!code.trim()) return
    setBusy(true)
    setError(null)
    try {
      await onCreate(code.trim())
      onOpenChange(false)
    } catch (e) {
      const details = e instanceof ApiRequestError ? e.details : undefined
      setError(firstDetail(details, 'item_code') ?? firstDetail(details) ?? (e as Error).message)
    } finally {
      setBusy(false)
    }
  }

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="max-w-sm">
        <DialogHeader>
          <DialogTitle>New {itemType.name} record</DialogTitle>
          <DialogDescription>
            Enter the ID your team already uses, for example a part number.
          </DialogDescription>
        </DialogHeader>
        <div className="grid gap-2 py-2">
          <Label htmlFor="new-record-id">ID</Label>
          <Input
            id="new-record-id"
            autoFocus
            placeholder="e.g. BRK-1042"
            value={code}
            onChange={(e) => setCode(e.target.value)}
            onKeyDown={(e) => e.key === 'Enter' && submit()}
            aria-invalid={!!error}
            className="font-mono"
          />
          {error && <p className="text-sm text-destructive">{error}</p>}
        </div>
        <DialogFooter>
          <Button variant="outline" onClick={() => onOpenChange(false)}>
            Cancel
          </Button>
          <Button onClick={submit} disabled={!code.trim() || busy}>
            {busy ? 'Creating...' : 'Create'}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
