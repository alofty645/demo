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
} from './types'

const API_BASE = '/api'

async function handleResponse<T>(response: Response): Promise<T> {
  if (!response.ok) {
    const error = (await response.json()) as ApiError
    throw new Error(error.error.message)
  }
  return response.json()
}

// Health
export async function checkHealth(): Promise<{ status: string; db: string }> {
  const response = await fetch(`${API_BASE}/health`)
  return handleResponse(response)
}

// Search
export async function search(query: string, limit = 20): Promise<SearchResult[]> {
  const response = await fetch(
    `${API_BASE}/search?q=${encodeURIComponent(query)}&limit=${limit}`
  )
  return handleResponse(response)
}

// Item Types
export async function listItemTypes(): Promise<ItemTypeWithFields[]> {
  const response = await fetch(`${API_BASE}/item-types`)
  return handleResponse(response)
}

export async function getItemType(slug: string): Promise<ItemTypeWithFields> {
  const response = await fetch(`${API_BASE}/item-types/${slug}`)
  return handleResponse(response)
}

export async function createItemType(data: CreateItemType): Promise<ItemTypeWithFields> {
  const response = await fetch(`${API_BASE}/item-types`, {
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
  const response = await fetch(`${API_BASE}/item-types/${slug}/fields`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(data),
  })
  return handleResponse(response)
}

export async function deleteField(slug: string, fieldId: string): Promise<void> {
  const response = await fetch(`${API_BASE}/item-types/${slug}/fields/${fieldId}`, {
    method: 'DELETE',
  })
  if (!response.ok) {
    const error = (await response.json()) as ApiError
    throw new Error(error.error.message)
  }
}

// Items
export async function listItems(slug: string): Promise<HydratedItem[]> {
  const response = await fetch(`${API_BASE}/item-types/${slug}/items`)
  return handleResponse(response)
}

export async function getItem(id: string): Promise<HydratedItemWithType> {
  const response = await fetch(`${API_BASE}/items/${id}`)
  return handleResponse(response)
}

export async function createItem(slug: string, data: CreateItem): Promise<HydratedItem> {
  const response = await fetch(`${API_BASE}/item-types/${slug}/items`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(data),
  })
  return handleResponse(response)
}

export async function updateItem(id: string, data: UpdateItem): Promise<HydratedItem> {
  const response = await fetch(`${API_BASE}/items/${id}`, {
    method: 'PATCH',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(data),
  })
  return handleResponse(response)
}

export async function getItemGraph(id: string): Promise<ItemGraph> {
  const response = await fetch(`${API_BASE}/items/${id}/graph`)
  return handleResponse(response)
}

export async function getItemAudit(id: string): Promise<AuditLog[]> {
  const response = await fetch(`${API_BASE}/items/${id}/audit`)
  return handleResponse(response)
}

// Links
export async function clearSuspect(linkId: string): Promise<void> {
  const response = await fetch(`${API_BASE}/links/${linkId}/clear-suspect`, {
    method: 'POST',
  })
  if (!response.ok) {
    const error = (await response.json()) as ApiError
    throw new Error(error.error.message)
  }
}
