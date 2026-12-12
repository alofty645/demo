// API Types matching backend models

export interface ItemType {
  id: string
  name: string
  slug: string
  code_prefix: string
  description: string | null
  icon: string
  label_field_key: string | null
  next_item_number: number
  is_external: boolean
  external_source: string | null
  created_at: string
}

export interface FieldDefinition {
  id: string
  item_type_id: string
  name: string
  key: string
  data_type: 'text' | 'number' | 'boolean' | 'enum' | 'unit_number' | 'record_link' | 'lookup'
  config: FieldConfig
  is_required: boolean
  display_order: number
}

export interface FieldConfig {
  options?: string[]
  unit?: string
  target_item_type_id?: string
  display_field_key?: string
}

export interface ItemTypeWithFields {
  id: string
  name: string
  slug: string
  code_prefix: string
  description: string | null
  icon: string
  label_field_key: string | null
  next_item_number: number
  is_external: boolean
  external_source: string | null
  created_at: string
  fields: FieldDefinition[]
  item_count: number
}

export interface HydratedLink {
  link_id: string
  target_id: string
  target_item_code: string
  target_revision: string
  target_label: string
  display_value: unknown
  target_type_slug: string
  is_suspect: boolean
  pinned_target_revision: string | null
}

export type LifecycleState = 'Draft' | 'Released' | 'Obsolete'

export interface HydratedItem {
  id: string
  item_code: string
  revision: string
  is_latest: boolean
  /** Optional until the backend exposes it; treat missing as Draft. */
  lifecycle_state?: LifecycleState
  label: string
  properties: Record<string, unknown>
  links: Record<string, HydratedLink>
  /** Resolved lookup values keyed by lookup field key (newer backends only). */
  lookups?: Record<string, unknown>
  created_at: string
  updated_at: string
}

export interface ItemTypeInfo {
  name: string
  slug: string
  icon: string
}

export interface RevisionInfo {
  id: string
  revision: string
  is_latest: boolean
  lifecycle_state?: LifecycleState
  created_at: string
}

export interface HydratedItemWithType extends HydratedItem {
  item_type: ItemTypeInfo
  revisions: RevisionInfo[]
}

export interface InboundLink {
  link_id: string
  source_id: string
  source_item_code: string
  source_revision: string
  source_label: string
  source_field_key: string
  is_suspect: boolean
  pinned_target_revision: string | null
}

export interface InboundLinkGroup {
  item_type: ItemTypeInfo
  items: InboundLink[]
}

export interface ItemGraph {
  outbound: HydratedLink[]
  inbound: InboundLinkGroup[]
}

export interface AuditLog {
  id: string
  item_id: string
  action: string
  field_key: string | null
  old_value: unknown
  new_value: unknown
  changed_by: string
  changed_at: string
  revision: string
}

export interface SearchResult {
  id: string
  item_code: string
  revision: string
  label: string
  item_type: ItemTypeInfo
}

export interface CreateItemType {
  name: string
  code_prefix: string
  description?: string
  icon?: string
  fields?: CreateFieldDefinition[]
}

export interface CreateFieldDefinition {
  name: string
  data_type: string
  config?: FieldConfig
  is_required?: boolean
  display_order?: number
}

export interface CreateItem {
  properties?: Record<string, unknown>
  links?: Record<string, string>
}

export interface UpdateItem {
  properties?: Record<string, unknown>
  links?: Record<string, string | null>
  /** The updated_at the client last saw; a mismatch is a 409 EDIT_CONFLICT. */
  expected_updated_at: string
}

export interface ApiError {
  error: {
    code: string
    message: string
    details?: Record<string, unknown>
  }
}

export type Role = 'Engineer' | 'Approver'

export interface User {
  id: string
  name: string
  title: string
  role: Role
}

/** details of a 409 EDIT_CONFLICT response */
export interface EditConflictDetails {
  current: HydratedItem
  changed_by: string
  changed_at: string
}
