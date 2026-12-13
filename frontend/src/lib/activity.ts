import type { WindchillChange } from '@/api/types'
import { describeWindchillChange } from '@/lib/windchill'
/** Display helpers for audit/activity rows. */

export const ACTION_LABELS: Record<string, string> = {
  CREATE: 'Created',
  UPDATE_FIELD: 'Edited',
  ADD_LINK: 'Linked',
  REMOVE_LINK: 'Unlinked',
  REVISE: 'New revision',
  SUBMIT: 'Submitted',
  APPROVE: 'Approved',
  APPROVE_STEP: 'Approved step',
  REJECT: 'Rejected',
  RELEASE: 'Released',
  OBSOLETE: 'Obsoleted',
  MARK_SUSPECT: 'Marked suspect',
  CLEAR_SUSPECT: 'Cleared suspect',
  IMPORT: 'Imported',
  BASELINE: 'Baselined',
  SET_OWNER: 'Owner changed',
  ATTACH: 'Attached file',
  DETACH: 'Removed file',
}

export function actionLabel(action: string): string {
  return ACTION_LABELS[action] ?? action
}

export function actionVariant(
  action: string
): 'success' | 'warning' | 'destructive' | 'info' | 'secondary' | 'outline' {
  switch (action) {
    case 'APPROVE':
    case 'APPROVE_STEP':
    case 'RELEASE':
      return 'success'
    case 'SUBMIT':
    case 'MARK_SUSPECT':
      return 'warning'
    case 'REJECT':
      return 'destructive'
    case 'CREATE':
    case 'REVISE':
      return 'info'
    case 'OBSOLETE':
      return 'secondary'
    default:
      return 'outline'
  }
}

/** Field key → display name; unknown keys (e.g. removed columns) show as stored. */
export type FieldLabeler = (key: string) => string

/** The audit field to show beside a change; lifecycle and revision changes say it in the action already. */
export function shownFieldKey(fieldKey: string | null): string | null {
  return fieldKey === 'lifecycle_state' ||
    fieldKey === 'revision' ||
    fieldKey === 'approval_step' ||
    fieldKey === 'owner' ||
    fieldKey === 'attachments'
    ? null
    : fieldKey
}

interface AuditChange {
  action: string
  old_value: unknown
  new_value: unknown
  link_target?: string | null
}

/** Old and new values to show: link rows name the linked record instead of its id. */
export function changeValues(e: AuditChange): { old: unknown; new: unknown } {
  const target = e.link_target ?? 'a linked record'
  switch (e.action) {
    case 'ADD_LINK':
      return { old: null, new: target }
    case 'REMOVE_LINK':
      return { old: target, new: null }
    case 'SET_OWNER':
      // null = the record goes by its table's owner
      return { old: e.old_value ?? 'Table owner', new: e.new_value ?? 'Table owner' }
    case 'MARK_SUSPECT': {
      const v = e.new_value as { reason?: string; windchill_change?: WindchillChange } | null
      if (v?.reason === 'windchill_changed' && v.windchill_change) {
        return {
          old: null,
          new: `Windchill ${v.windchill_change.number} changed: ${describeWindchillChange(v.windchill_change)}`,
        }
      }
      return { old: null, new: `${target} was revised` }
    }
    case 'ATTACH':
      return { old: null, new: fileName(e.new_value) }
    case 'DETACH':
      return { old: fileName(e.old_value), new: null }
    case 'BASELINE':
      // The baseline's name is the row's comment
      return { old: null, new: null }
    default:
      return { old: e.old_value, new: e.new_value }
  }
}

/** The file name in an ATTACH/DETACH row's value. */
function fileName(value: unknown): string {
  const v = value as { filename?: unknown } | null
  return typeof v?.filename === 'string' ? v.filename : 'a file'
}

/** A stored JSON value as short readable text. */
export function formatValue(value: unknown, label: FieldLabeler = (k) => k): string {
  if (value === null || value === undefined || value === '') return '—'
  if (typeof value === 'string') return value === 'InReview' ? 'In Review' : value
  if (typeof value === 'number' || typeof value === 'boolean') return String(value)
  if (typeof value === 'object' && value !== null && 'value' in value && 'unit' in value) {
    const v = value as { value: unknown; unit: unknown }
    return `${v.value} ${v.unit}`
  }
  if (typeof value === 'object' && value !== null && !Array.isArray(value)) {
    const parts = Object.entries(value as Record<string, unknown>).map(
      ([k, v]) => `${label(k)}: ${formatValue(v, label)}`
    )
    return parts.length ? parts.join(', ') : '—'
  }
  return JSON.stringify(value)
}

/** Local calendar date (yyyy-mm-dd) → ISO instant at the start of that day, in the person's zone. */
export function localDayStart(date: string, addDays = 0): string | undefined {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(date)
  if (!m) return undefined
  return new Date(Number(m[1]), Number(m[2]) - 1, Number(m[3]) + addDays).toISOString()
}
