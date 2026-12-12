import type { LifecycleState } from '@/api/types'

/** Records in these states can't be edited; a new revision is needed instead. */
export function isLocked(state: LifecycleState | undefined): boolean {
  return state === 'Released' || state === 'Obsolete'
}

export function lockReason(state: LifecycleState | undefined): string {
  if (state === 'Obsolete') {
    return "Obsolete records can't be edited. A newer revision has replaced it."
  }
  return "Released records can't be edited. Create a new revision to change it."
}
