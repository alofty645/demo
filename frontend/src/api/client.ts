import type {
  ItemTypeWithFields,
  HydratedItem,
  HydratedItemWithType,
  ItemGraph,
  AuditLog,
  SearchResult,
  CreateItemType,
  CreateFieldDefinition,
  CreateItem,
  UpdateItem,
  FieldWithViolations,
  UpdateFieldDefinition,
  ApiError,
  User,
  EditConflictDetails,
  ActivityFilters,
  ActivityPage,
  PendingApproval,
} from './types'
import { getActorId } from '@/lib/actor'

const API_BASE = '/api'

/** fetch with the demo identity header, so every write is stamped with the acting user. */
function apiFetch(path: string, init: RequestInit = {}): Promise<Response> {
  const headers = new Headers(init.headers)
  headers.set('X-Acting-As', getActorId())
  return fetch(path, { ...init, headers })
}

/** Error thrown for non-2xx API responses. Keeps the HTTP status and error code. */
export class ApiRequestError extends Error {
  status: number
  code: string
  details?: Record<string, unknown>

  constructor(status: number, code: string, message: string, details?: Record<string, unknown>) {
    super(message)
    this.name = 'ApiRequestError'
    this.status = status
    this.code = code
    this.details = details
  }
}

/** Details of a 409 EDIT_CONFLICT, or null for any other error. */
export function editConflictDetails(error: unknown): EditConflictDetails | null {
  if (error instanceof ApiRequestError && error.code === 'EDIT_CONFLICT' && error.details) {
    return error.details as unknown as EditConflictDetails
  }
  return null
}

async function toApiError(response: Response): Promise<ApiRequestError> {
  try {
    const body = (await response.json()) as ApiError
    return new ApiRequestError(
      response.status,
      body.error.code,
      body.error.message,
      body.error.details
    )
  } catch {
    return new ApiRequestError(response.status, 'UNKNOWN', `Request failed (${response.status})`)
  }
}

async function handleResponse<T>(response: Response): Promise<T> {
  if (!response.ok) {
    throw await toApiError(response)
  }
  return response.json()
}

// Health
export async function checkHealth(): Promise<{ status: string; db: string }> {
  const response = await apiFetch(`${API_BASE}/health`)
  return handleResponse(response)
}

// Demo users
export async function listUsers(): Promise<User[]> {
  const response = await apiFetch(`${API_BASE}/users`)
  return handleResponse(response)
}

// Search
/** Search latest records. With `typeSlug`, only that table, and an empty query lists it. */
export async function search(query: string, limit = 20, typeSlug?: string): Promise<SearchResult[]> {
  const typeParam = typeSlug ? `&type=${encodeURIComponent(typeSlug)}` : ''
  const response = await apiFetch(
    `${API_BASE}/search?q=${encodeURIComponent(query)}&limit=${limit}${typeParam}`
  )
  return handleResponse(response)
}

// Item Types
export async function listItemTypes(): Promise<ItemTypeWithFields[]> {
  const response = await apiFetch(`${API_BASE}/item-types`)
  return handleResponse(response)
}

export async function getItemType(slug: string): Promise<ItemTypeWithFields> {
  const response = await apiFetch(`${API_BASE}/item-types/${slug}`)
  return handleResponse(response)
}

export async function createItemType(data: CreateItemType): Promise<ItemTypeWithFields> {
  const response = await apiFetch(`${API_BASE}/item-types`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(data),
  })
  return handleResponse(response)
}

export async function createField(
  slug: string,
  data: CreateFieldDefinition
): Promise<FieldWithViolations> {
  const response = await apiFetch(`${API_BASE}/item-types/${slug}/fields`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(data),
  })
  return handleResponse(response)
}

/** Change a column's rules or required flag. */
export async function updateField(
  slug: string,
  fieldId: string,
  data: UpdateFieldDefinition
): Promise<FieldWithViolations> {
  const response = await apiFetch(`${API_BASE}/item-types/${slug}/fields/${fieldId}`, {
    method: 'PATCH',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(data),
  })
  return handleResponse(response)
}

export async function deleteField(slug: string, fieldId: string): Promise<void> {
  const response = await apiFetch(`${API_BASE}/item-types/${slug}/fields/${fieldId}`, {
    method: 'DELETE',
  })
  if (!response.ok) {
    throw await toApiError(response)
  }
}

// Items
export async function listItems(slug: string): Promise<HydratedItem[]> {
  const response = await apiFetch(`${API_BASE}/item-types/${slug}/items`)
  return handleResponse(response)
}

export async function getItem(id: string): Promise<HydratedItemWithType> {
  const response = await apiFetch(`${API_BASE}/items/${id}`)
  return handleResponse(response)
}

export async function createItem(slug: string, data: CreateItem): Promise<HydratedItem> {
  const response = await apiFetch(`${API_BASE}/item-types/${slug}/items`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(data),
  })
  return handleResponse(response)
}

export async function updateItem(id: string, data: UpdateItem): Promise<HydratedItem> {
  const response = await apiFetch(`${API_BASE}/items/${id}`, {
    method: 'PATCH',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(data),
  })
  return handleResponse(response)
}

/** Release an In Review item directly (tests/scripts; the UI uses approveItem). */
export async function releaseItem(id: string): Promise<HydratedItem> {
  const response = await apiFetch(`${API_BASE}/items/${id}/release`, { method: 'POST' })
  return handleResponse(response)
}

/** Create a new revision from a Released item. Returns the new revision. */
export async function reviseItem(id: string): Promise<HydratedItem> {
  const response = await apiFetch(`${API_BASE}/items/${id}/revise`, { method: 'POST' })
  return handleResponse(response)
}

export async function getItemGraph(id: string): Promise<ItemGraph> {
  const response = await apiFetch(`${API_BASE}/items/${id}/graph`)
  return handleResponse(response)
}

export async function getItemAudit(id: string): Promise<AuditLog[]> {
  const response = await apiFetch(`${API_BASE}/items/${id}/audit`)
  return handleResponse(response)
}

// Links
export async function clearSuspect(linkId: string): Promise<void> {
  const response = await apiFetch(`${API_BASE}/links/${linkId}/clear-suspect`, {
    method: 'POST',
  })
  if (!response.ok) {
    throw await toApiError(response)
  }
}

// Approvals

/** Submit a Draft for approval. 409 while it has suspect links. */
export async function submitItem(id: string, note?: string): Promise<HydratedItem> {
  const response = await apiFetch(`${API_BASE}/items/${id}/submit`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ note: note || null }),
  })
  return handleResponse(response)
}

/** Approve (and release) an In Review item. 403 for engineers or the submitter. */
export async function approveItem(id: string): Promise<HydratedItem> {
  const response = await apiFetch(`${API_BASE}/items/${id}/approve`, { method: 'POST' })
  return handleResponse(response)
}

/** Reject an In Review item back to Draft; the comment is required. */
export async function rejectItem(id: string, comment: string): Promise<HydratedItem> {
  const response = await apiFetch(`${API_BASE}/items/${id}/reject`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ comment }),
  })
  return handleResponse(response)
}

export async function listApprovals(): Promise<PendingApproval[]> {
  const response = await apiFetch(`${API_BASE}/approvals`)
  return handleResponse(response)
}

// Activity

export function activityParams(filters: ActivityFilters, cursor?: string | null): URLSearchParams {
  const params = new URLSearchParams()
  if (filters.type) params.set('type', filters.type)
  if (filters.item_code) params.set('item_code', filters.item_code)
  if (filters.user_id) params.set('user_id', filters.user_id)
  if (filters.action && filters.action.length > 0) params.set('action', filters.action.join(','))
  if (filters.from) params.set('from', filters.from)
  if (filters.to) params.set('to', filters.to)
  if (filters.q) params.set('q', filters.q)
  if (cursor) params.set('cursor', cursor)
  return params
}

export async function listActivity(
  filters: ActivityFilters,
  cursor?: string | null
): Promise<ActivityPage> {
  const response = await apiFetch(`${API_BASE}/activity?${activityParams(filters, cursor)}`)
  return handleResponse(response)
}

/** Download every matching row as CSV (same filters, no paging). */
export async function downloadActivityCsv(filters: ActivityFilters): Promise<void> {
  const params = activityParams(filters)
  params.set('format', 'csv')
  const response = await apiFetch(`${API_BASE}/activity?${params}`)
  if (!response.ok) {
    throw await toApiError(response)
  }
  const blob = await response.blob()
  const url = URL.createObjectURL(blob)
  const a = document.createElement('a')
  a.href = url
  a.download = `activity-${new Date().toISOString().slice(0, 10)}.csv`
  document.body.appendChild(a)
  a.click()
  a.remove()
  URL.revokeObjectURL(url)
}
