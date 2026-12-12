import type { IssueKind } from '@/api/types'

/** Data quality issue kinds, in dashboard order. */
export const ISSUE_LABELS: Record<IssueKind, string> = {
  missing_required: 'Missing required values',
  duplicate: 'Duplicates',
  out_of_range: 'Out of range',
  pattern_mismatch: 'Wrong format',
  obsolete_link: 'Links to obsolete records',
}
