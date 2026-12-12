import { useRef, useState } from 'react'
import { useMutation, useQueryClient } from '@tanstack/react-query'
import { toast } from 'sonner'
import {
  Download,
  Eye,
  FileImage,
  FileSpreadsheet,
  FileText,
  File as FileIcon,
  Loader2,
  Lock,
  Paperclip,
  Trash2,
  Upload,
} from 'lucide-react'
import { deleteAttachment, downloadAttachment, uploadAttachment } from '@/api/client'
import type { Attachment } from '@/api/types'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { AttachmentPreviewDialog } from '@/components/attachments/AttachmentPreviewDialog'
import {
  ACCEPT_ATTRIBUTE,
  ACCEPTED_TEXT,
  formatBytes,
  precheckFile,
  useAttachments,
} from '@/lib/attachments'
import { cn, formatDate } from '@/lib/utils'

function iconFor(a: Attachment) {
  if (a.preview === 'image') return FileImage
  if (a.preview === 'pdf') return FileText
  if (/\.(xlsx?|csv)$/i.test(a.filename)) return FileSpreadsheet
  if (a.preview === 'text') return FileText
  return FileIcon
}

/**
 * One revision's files: preview, download, and (on a Draft) add or remove.
 * `lockedReason` explains why files can't change, e.g. on a Released revision.
 */
export function AttachmentsPanel({
  itemId,
  editable,
  lockedReason,
}: {
  itemId: string
  editable: boolean
  lockedReason?: string
}) {
  const queryClient = useQueryClient()
  const inputRef = useRef<HTMLInputElement>(null)
  const [dragging, setDragging] = useState(false)
  const [uploading, setUploading] = useState<string | null>(null)
  const [previewing, setPreviewing] = useState<Attachment | null>(null)
  const [removing, setRemoving] = useState<Attachment | null>(null)
  const { data: files = [], isLoading } = useAttachments(itemId)

  const refresh = () => {
    queryClient.invalidateQueries({ queryKey: ['attachments', itemId] })
    queryClient.invalidateQueries({ queryKey: ['itemAudit'] })
    queryClient.invalidateQueries({ queryKey: ['activity'] })
  }

  const upload = async (list: FileList | File[]) => {
    const all = Array.from(list)
    let added = 0
    for (const file of all) {
      const problem = precheckFile(file)
      if (problem) {
        toast.error(problem, { description: `Attach ${ACCEPTED_TEXT}.` })
        continue
      }
      setUploading(file.name)
      try {
        await uploadAttachment(itemId, file)
        added++
      } catch (e) {
        const err = e as Error & { details?: Record<string, unknown> }
        const detail = typeof err.details?.file === 'string' ? err.details.file : err.message
        toast.error(`${file.name} was not attached`, { description: detail })
      }
    }
    setUploading(null)
    if (added) {
      toast.success(added === 1 ? 'File attached' : `${added} files attached`)
      refresh()
    }
  }

  const download = (a: Attachment) =>
    downloadAttachment(a).catch((e: Error) => toast.error(`Download failed: ${e.message}`))

  const removeMutation = useMutation({
    mutationFn: (a: Attachment) => deleteAttachment(a.id),
    onSuccess: (_, a) => {
      setRemoving(null)
      toast.success(`Removed ${a.filename}`)
      refresh()
    },
    onError: (e: Error) => {
      setRemoving(null)
      toast.error(e.message)
    },
  })

  return (
    <div className="space-y-3 py-4">
      {editable ? (
        <div
          className={cn(
            'rounded-md border border-dashed p-4 text-center text-sm transition-colors',
            dragging ? 'border-primary bg-primary/5' : 'border-muted-foreground/30'
          )}
          onDragOver={(e) => {
            e.preventDefault()
            setDragging(true)
          }}
          onDragLeave={() => setDragging(false)}
          onDrop={(e) => {
            e.preventDefault()
            setDragging(false)
            if (!uploading && e.dataTransfer.files.length) void upload(e.dataTransfer.files)
          }}
        >
          {uploading ? (
            <p className="flex items-center justify-center gap-2 text-muted-foreground">
              <Loader2 className="h-4 w-4 animate-spin" />
              Attaching {uploading}…
            </p>
          ) : (
            <>
              <p className="text-muted-foreground">Drop files here, or</p>
              <Button
                variant="outline"
                size="sm"
                className="mt-2"
                onClick={() => inputRef.current?.click()}
              >
                <Upload className="h-3.5 w-3.5 mr-1" />
                Choose files
              </Button>
              <p className="text-xs text-muted-foreground mt-2">{ACCEPTED_TEXT}</p>
            </>
          )}
          <input
            ref={inputRef}
            type="file"
            multiple
            accept={ACCEPT_ATTRIBUTE}
            className="hidden"
            onChange={(e) => {
              if (e.target.files?.length) void upload(e.target.files)
              e.target.value = ''
            }}
          />
        </div>
      ) : (
        lockedReason && (
          <p className="flex items-start gap-2 text-xs text-muted-foreground">
            <Lock className="h-3.5 w-3.5 mt-0.5 shrink-0" />
            {lockedReason}
          </p>
        )
      )}

      {isLoading ? (
        <p className="text-sm text-muted-foreground">Loading files…</p>
      ) : files.length === 0 ? (
        <p className="text-sm text-muted-foreground flex items-center gap-2">
          <Paperclip className="h-4 w-4" />
          No files on this revision yet.
        </p>
      ) : (
        <ul className="space-y-1.5">
          {files.map((a) => {
            const Icon = iconFor(a)
            const canPreview = a.preview !== 'none'
            return (
              <li
                key={a.id}
                className="flex items-center gap-2 rounded-md bg-muted/50 p-2 text-sm"
                data-testid="attachment-row"
              >
                <Icon className="h-5 w-5 shrink-0 text-muted-foreground" />
                <button
                  type="button"
                  className={cn(
                    'min-w-0 flex-1 text-left',
                    canPreview && 'hover:underline cursor-pointer'
                  )}
                  onClick={() => (canPreview ? setPreviewing(a) : void download(a))}
                  title={canPreview ? 'Preview' : 'Download'}
                >
                  <span className="block truncate font-medium">{a.filename}</span>
                  <span className="block text-xs text-muted-foreground truncate">
                    {formatBytes(a.size_bytes)} · {a.uploaded_by} · {formatDate(a.uploaded_at)}
                  </span>
                </button>
                {canPreview && (
                  <Button
                    variant="ghost"
                    size="icon"
                    className="h-7 w-7"
                    title="Preview"
                    aria-label={`Preview ${a.filename}`}
                    onClick={() => setPreviewing(a)}
                  >
                    <Eye className="h-3.5 w-3.5" />
                  </Button>
                )}
                <Button
                  variant="ghost"
                  size="icon"
                  className="h-7 w-7"
                  title="Download"
                  aria-label={`Download ${a.filename}`}
                  onClick={() => void download(a)}
                >
                  <Download className="h-3.5 w-3.5" />
                </Button>
                {editable && (
                  <Button
                    variant="ghost"
                    size="icon"
                    className="h-7 w-7 text-muted-foreground hover:text-destructive"
                    title="Remove"
                    aria-label={`Remove ${a.filename}`}
                    onClick={() => setRemoving(a)}
                  >
                    <Trash2 className="h-3.5 w-3.5" />
                  </Button>
                )}
              </li>
            )
          })}
        </ul>
      )}

      <AttachmentPreviewDialog
        attachment={previewing}
        onClose={() => setPreviewing(null)}
        onDownload={(a) => void download(a)}
      />

      <Dialog
        open={!!removing}
        onOpenChange={(open) => !open && !removeMutation.isPending && setRemoving(null)}
      >
        <DialogContent>
          <DialogHeader>
            <DialogTitle>Remove {removing?.filename}?</DialogTitle>
            <DialogDescription>
              It comes off this Draft revision. Earlier released revisions keep their copy, and the
              removal is recorded in the activity log.
            </DialogDescription>
          </DialogHeader>
          <DialogFooter>
            <Button
              variant="outline"
              onClick={() => setRemoving(null)}
              disabled={removeMutation.isPending}
            >
              Cancel
            </Button>
            <Button
              variant="destructive"
              onClick={() => removing && removeMutation.mutate(removing)}
              disabled={removeMutation.isPending}
            >
              {removeMutation.isPending ? 'Removing…' : 'Remove'}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  )
}
