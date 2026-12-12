import type { LifecycleState } from '@/api/types'

/** Only Drafts are editable, matching the backend; every other state is locked. */
export function isLocked(state: LifecycleState | undefined): boolean {
  return state !== undefined && state !== 'Draft'
}

/** Display label: the API value is `InReview`. */
export function lifecycleLabel(state: LifecycleState | undefined): string {
  return state === 'InReview' ? 'In Review' : (state ?? 'Draft')
}

export function lockReason(state: LifecycleState | undefined): string {
  if (state === 'InReview') {
    return "Waiting for approval, so it can't be edited. An approver can reject it back to Draft."
  }
  if (state === 'Obsolete') {
    return "Obsolete records can't be edited. A newer revision has replaced it."
  }
  return "Released records can't be edited. Create a new revision to change it."
}
