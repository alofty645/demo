import type { LifecycleState } from '@/api/types'

/** Only Drafts are editable, matching the backend; every other state is locked. */
export function isLocked(state: LifecycleState | undefined): boolean {
  return state !== undefined && state !== 'Draft'
}

export function lockReason(state: LifecycleState | undefined): string {
  if (state === 'Obsolete') {
    return "Obsolete records can't be edited. A newer revision has replaced it."
  }
  return "Released records can't be edited. Create a new revision to change it."
}
