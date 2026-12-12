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
  FieldDefinition,
  ApiError,
  User,
  EditConflictDetails,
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
export async function search(query: string, limit = 20): Promise<SearchResult[]> {
  const response = await apiFetch(
    `${API_BASE}/search?q=${encodeURIComponent(query)}&limit=${limit}`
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
): Promise<FieldDefinition> {
  const response = await apiFetch(`${API_BASE}/item-types/${slug}/fields`, {
    method: 'POST',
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

/** Release a Draft item. Rejects with status 409 if it has suspect links. */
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
