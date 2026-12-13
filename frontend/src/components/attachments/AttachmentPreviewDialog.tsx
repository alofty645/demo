import { useEffect, useState } from 'react'
import { Download, ExternalLink, Loader2 } from 'lucide-react'
import { fetchAttachmentBlob } from '@/api/client'
import type { Attachment } from '@/api/types'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { formatBytes, TEXT_PREVIEW_BYTES } from '@/lib/attachments'
import { formatDate } from '@/lib/utils'

interface Loaded {
  url: string
  text?: string
  truncated?: boolean
}

/**
 * Shows an image, PDF or text file in the app. The file is fetched as a blob
 * (with the sign-in headers) and shown from a local blob: URL, which is revoked
 * when the dialog closes.
 */
export function AttachmentPreviewDialog({
  attachment,
  onClose,
  onDownload,
}: {
  attachment: Attachment | null
  onClose: () => void
  onDownload: (a: Attachment) => void
}) {
  const [loaded, setLoaded] = useState<Loaded | null>(null)
  const [error, setError] = useState<string | null>(null)

  useEffect(() => {
    if (!attachment) return
    let cancelled = false
    let url: string | null = null
    setLoaded(null)
    setError(null)
    fetchAttachmentBlob(attachment)
      .then(async (blob) => {
        if (cancelled) return
        url = URL.createObjectURL(blob)
        if (attachment.preview === 'text') {
          const head = blob.slice(0, TEXT_PREVIEW_BYTES)
          const text = new TextDecoder('utf-8').decode(await head.arrayBuffer())
          if (cancelled) return
          setLoaded({ url, text, truncated: blob.size > TEXT_PREVIEW_BYTES })
        } else {
          setLoaded({ url })
        }
      })
      .catch((e: Error) => !cancelled && setError(e.message))
    return () => {
      cancelled = true
      if (url) URL.revokeObjectURL(url)
    }
  }, [attachment])

  return (
    <Dialog open={!!attachment} onOpenChange={(open) => !open && onClose()}>
      <DialogContent className="max-w-5xl w-[92vw] h-[88vh] flex flex-col gap-3">
        {attachment && (
          <>
            <DialogHeader>
              <DialogTitle className="pr-8 truncate">{attachment.filename}</DialogTitle>
              <DialogDescription>
                {formatBytes(attachment.size_bytes)} · added by {attachment.uploaded_by}{' '}
                {formatDate(attachment.uploaded_at)}
              </DialogDescription>
            </DialogHeader>
            <div className="flex gap-2">
              <Button variant="outline" size="sm" onClick={() => onDownload(attachment)}>
                <Download className="h-3.5 w-3.5 mr-1" />
                Download
              </Button>
              {loaded && attachment.preview === 'pdf' && (
                <Button variant="ghost" size="sm" asChild>
                  <a href={loaded.url} target="_blank" rel="noopener noreferrer">
                    <ExternalLink className="h-3.5 w-3.5 mr-1" />
                    Open in new tab
                  </a>
                </Button>
              )}
            </div>
            <div className="flex-1 min-h-0 rounded-md border bg-muted/30 overflow-auto flex items-center justify-center">
              {error ? (
                <p className="text-sm text-destructive p-4">{error}</p>
              ) : !loaded ? (
                <Loader2 className="h-6 w-6 animate-spin text-muted-foreground" />
              ) : attachment.preview === 'image' ? (
                <img
                  src={loaded.url}
                  alt={attachment.filename}
                  className="max-h-full max-w-full object-contain"
                />
              ) : attachment.preview === 'pdf' ? (
                <iframe
                  src={loaded.url}
                  title={attachment.filename}
                  className="w-full h-full bg-white"
                />
              ) : attachment.preview === 'text' ? (
                <div className="w-full h-full">
                  <pre className="text-xs font-mono p-3 whitespace-pre-wrap break-all">
                    {loaded.text}
                  </pre>
                  {loaded.truncated && (
                    <p className="text-xs text-muted-foreground px-3 pb-3">
                      Showing the first 200 KB. Download the file to see all of it.
                    </p>
                  )}
                </div>
              ) : (
                <p className="text-sm text-muted-foreground p-4">
                  This file can't be shown here. Download it to open it.
                </p>
              )}
            </div>
          </>
        )}
      </DialogContent>
    </Dialog>
  )
}
