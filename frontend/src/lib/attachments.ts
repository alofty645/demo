/** File attachment helpers shared by the panel and the preview. */
import { useQuery } from '@tanstack/react-query'
import { listAttachments } from '@/api/client'

/** One revision's files (shared by the panel and the inspector's tab count). */
export function useAttachments(itemId: string | undefined) {
  return useQuery({
    queryKey: ['attachments', itemId],
    queryFn: () => listAttachments(itemId!),
    enabled: !!itemId,
  })
}

/** Same limit as the API (backend/src/attachments.rs). */
export const MAX_ATTACHMENT_BYTES = 25 * 1024 * 1024

/** Extensions the API accepts; it also checks each file's contents. */
export const ACCEPTED_EXTENSIONS = [
  'pdf',
  'png',
  'jpg',
  'jpeg',
  'gif',
  'webp',
  'txt',
  'log',
  'csv',
  'xlsx',
  'xls',
  'docx',
  'doc',
  'pptx',
  'step',
  'stp',
]

export const ACCEPT_ATTRIBUTE = ACCEPTED_EXTENSIONS.map((e) => `.${e}`).join(',')

export const ACCEPTED_TEXT =
  'PDF, images (PNG, JPEG, GIF, WebP), text or CSV, Excel, Word, PowerPoint and STEP files up to 25 MB'

/** Why a file will be refused before it is sent, or null if it looks fine. */
export function precheckFile(file: File): string | null {
  const ext = file.name.includes('.') ? file.name.split('.').pop()!.toLowerCase() : ''
  if (!ACCEPTED_EXTENSIONS.includes(ext)) {
    return `${file.name}: this file type can't be attached`
  }
  if (file.size === 0) return `${file.name} is empty`
  if (file.size > MAX_ATTACHMENT_BYTES) return `${file.name} is over 25 MB`
  return null
}

export function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`
  if (bytes < 1024 * 1024) return `${Math.round(bytes / 1024)} KB`
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`
}

/** Text previews show this much of a file. */
export const TEXT_PREVIEW_BYTES = 200 * 1024
