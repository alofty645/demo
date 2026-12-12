import { toast } from 'sonner'
import { ApiRequestError, editConflictDetails } from '@/api/client'

/** "just now", "2 minutes ago", "3 hours ago", "2 days ago" */
export function relativeTime(iso: string, now: Date = new Date()): string {
  const seconds = Math.max(0, Math.round((now.getTime() - new Date(iso).getTime()) / 1000))
  if (seconds < 45) return 'just now'
  const units: [number, string][] = [
    [60 * 60 * 24, 'day'],
    [60 * 60, 'hour'],
    [60, 'minute'],
  ]
  for (const [size, name] of units) {
    const n = Math.round(seconds / size)
    if (n >= 1 && seconds >= size * 0.75) return `${n} ${name}${n === 1 ? '' : 's'} ago`
  }
  return 'just now'
}

/**
 * Show the right message when a save is refused because the record changed
 * (409 EDIT_CONFLICT) or became locked in the meantime (409 RECORD_LOCKED).
 * Returns false for any other error so the caller can show its own message.
 */
export function notifySaveRefused(error: unknown, onReload: () => void): boolean {
  const conflict = editConflictDetails(error)
  if (conflict) {
    toast.error(
      `${conflict.changed_by} changed this ${relativeTime(conflict.changed_at)}. Reload to see their changes.`,
      { action: { label: 'Reload', onClick: onReload }, duration: 15000 }
    )
    return true
  }
  if (error instanceof ApiRequestError && error.code === 'RECORD_LOCKED') {
    toast.error('This record is locked', {
      description: error.message,
      action: { label: 'Reload', onClick: onReload },
    })
    onReload()
    return true
  }
  return false
}
