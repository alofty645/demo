import { ApiRequestError } from '@/api/client'
import type { FieldDefinition, HydratedLink } from '@/api/types'

/** A hydrated link value as a list: multi fields are arrays, single fields one object. */
export function linkList(value: HydratedLink | HydratedLink[] | undefined | null): HydratedLink[] {
  if (!value) return []
  return Array.isArray(value) ? value : [value]
}

/** Text shown for a link: the configured display field, else the target's label. */
export function linkText(link: HydratedLink): string {
  return link.display_value != null && link.display_value !== ''
    ? String(link.display_value)
    : link.target_label
}

/** First message from a 422 details object, for showing inline. */
export function firstDetail(
  details: Record<string, unknown> | undefined,
  key?: string
): string | null {
  if (!details) return null
  const value = key ? details[key] : Object.values(details)[0]
  return typeof value === 'string' ? value : null
}

/**
 * A 422's first field message, prefixed with the field's display name
 * ("Weight kg: Must be at most 500"); null for any other error.
 */
export function validationMessage(error: unknown, fields?: FieldDefinition[]): string | null {
  if (!(error instanceof ApiRequestError) || !error.details) return null
  const [key, value] = Object.entries(error.details)[0] ?? []
  if (typeof value !== 'string') return null
  const name = fields?.find((f) => f.key === key)?.name
  return name ? `${name}: ${value}` : value
}

/** A record chosen in the link picker. */
export interface PickedRecord {
  id: string
  item_code: string
  label: string
}

export function pickedFromLink(link: HydratedLink): PickedRecord {
  return { id: link.target_id, item_code: link.target_item_code, label: link.target_label }
}
