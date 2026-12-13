import type {
  ItemTypeWithFields,
  ItemTypeView,
  DesignAuditRow,
  NoteVersion,
  FieldDefinition,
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
  ImportPreview,
  ImportOptions,
  ImportResult,
  QualityReport,
  IssueKind,
  BulkUpdateRow,
  ChartConfig,
  ChartData,
  ChartFilter,
  ChartInput,
  ChartKind,
  ChartSelection,
  Dashboard,
  DashboardChart,
  ReportSchedule,
  ReportScheduleInput,
  ReportSnapshot,
  ReportSnapshotInfo,
  SharedDashboard,
  SharedDashboardInfo,
  RevisionHistoryEntry,
  RevisionCompare,
  BaselineSummary,
  BaselineDetail,
  BaselineCompare,
  CreateBaseline,
  CreateMultiBaseline,
  RelationshipGraph,
  Impact,
  ChangeNoticeSummary,
  ApprovalFlow,
  ApprovalFlowStepInput,
  ItemApproval,
  NotificationList,
  GridViewState,
  SavedView,
  WindchillColumnInput,
  WindchillHit,
  WindchillKind,
  WindchillPull,
  WindchillPullInput,
  WindchillPullPreview,
  WindchillResolved,
  WindchillStatus,
  FormatRule,
  FormatRules,
  Group,
  GroupInput,
  MyWork,
  OwnerRef,
  OwnerInfo,
  TableOwner,
  DraftInfo,
  DesignDraftDetail,
  DesignDraftSummary,
  DashboardFlow,
  Attachment,
} from './types'
import { getActorId } from '@/lib/actor'
import { accessToken, authMode, signIn } from '@/lib/auth'

const API_BASE = '/api'

/**
 * fetch with the caller's identity, so every write is stamped with who made it:
 * the Entra access token when sign-in is on, else the demo "acting as" header.
 */
async function apiFetch(path: string, init: RequestInit = {}): Promise<Response> {
  const headers = new Headers(init.headers)
  if (authMode() === 'entra') {
    const token = await accessToken()
    if (!token) {
      await signIn()
      throw new ApiRequestError(401, 'UNAUTHORIZED', 'Signing you in again…')
    }
    headers.set('Authorization', `Bearer ${token}`)
  } else {
    headers.set('X-Acting-As', getActorId())
  }
  const response = await fetch(path, { ...init, headers })
  if (response.status === 401 && authMode() === 'entra') {
    await signIn()
  }
  return response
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

// Groups and owners
export async function listGroups(): Promise<Group[]> {
  return handleResponse(await apiFetch(`${API_BASE}/groups`))
}

export async function createGroup(input: GroupInput): Promise<Group> {
  return handleResponse(
    await apiFetch(`${API_BASE}/groups`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(input),
    })
  )
}

export async function updateGroup(id: string, input: GroupInput): Promise<Group> {
  return handleResponse(
    await apiFetch(`${API_BASE}/groups/${id}`, {
      method: 'PATCH',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(input),
    })
  )
}

export async function deleteGroup(id: string): Promise<void> {
  const response = await apiFetch(`${API_BASE}/groups/${id}`, { method: 'DELETE' })
  if (!response.ok) throw await toApiError(response)
}

export async function getTableOwner(slug: string, design?: string | null): Promise<TableOwner> {
  return handleResponse(await apiFetch(`${API_BASE}/item-types/${slug}/owner${draftQs(design)}`))
}

/** Set the table's default owner (into a table design draft with `design`). */
export async function setTableOwner(
  slug: string,
  owner: OwnerRef | null,
  design?: string | null
): Promise<TableOwner> {
  return handleResponse(
    await apiFetch(`${API_BASE}/item-types/${slug}/owner${draftQs(design)}`, {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ owner }),
    })
  )
}

/** Set (or clear, with null) the records' own owner. */
export async function setRecordOwner(
  itemIds: string[],
  owner: OwnerRef | null
): Promise<HydratedItem[]> {
  return handleResponse(
    await apiFetch(`${API_BASE}/items/owner`, {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ item_ids: itemIds, owner }),
    })
  )
}

export async function getMyWork(): Promise<MyWork> {
  return handleResponse(await apiFetch(`${API_BASE}/my-work`))
}

// Users
export async function listUsers(): Promise<User[]> {
  const response = await apiFetch(`${API_BASE}/users`)
  return handleResponse(response)
}

/** The signed-in person, or the demo user being acted as. */
export async function getMe(): Promise<User> {
  const response = await apiFetch(`${API_BASE}/me`)
  return handleResponse(response)
}

// Search
/** Search latest records. With `typeSlug`, only that table, and an empty query lists it. */
export async function search(
  query: string,
  limit = 20,
  typeSlug?: string
): Promise<SearchResult[]> {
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

/** A table; with `design`, as its table design draft would make it. */
export async function getItemType(slug: string, design?: string | null): Promise<ItemTypeView> {
  const response = await apiFetch(`${API_BASE}/item-types/${slug}${draftQs(design)}`)
  return handleResponse(response)
}

/** Open (or resume) the acting person's table design draft. */
export async function openTableDraft(slug: string): Promise<DraftInfo> {
  return handleResponse(await apiFetch(`${API_BASE}/item-types/${slug}/draft`, { method: 'POST' }))
}

/** Published design changes (tables and dashboards), newest first. */
export async function listDesignAudit(
  params: { item_type?: string; dashboard?: string; limit?: number } = {}
): Promise<DesignAuditRow[]> {
  const qs = new URLSearchParams()
  if (params.item_type) qs.set('item_type', params.item_type)
  if (params.dashboard) qs.set('dashboard', params.dashboard)
  if (params.limit) qs.set('limit', String(params.limit))
  const q = qs.toString()
  return handleResponse(await apiFetch(`${API_BASE}/design-audit${q ? `?${q}` : ''}`))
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
  data: CreateFieldDefinition,
  design?: string | null
): Promise<FieldWithViolations> {
  const response = await apiFetch(`${API_BASE}/item-types/${slug}/fields${draftQs(design)}`, {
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
  data: UpdateFieldDefinition,
  design?: string | null
): Promise<FieldWithViolations> {
  const response = await apiFetch(
    `${API_BASE}/item-types/${slug}/fields/${fieldId}${draftQs(design)}`,
    {
      method: 'PATCH',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(data),
    }
  )
  return handleResponse(response)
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

/** Every revision of the record, oldest first, with who started and released it. */
export async function getItemRevisions(id: string): Promise<RevisionHistoryEntry[]> {
  const response = await apiFetch(`${API_BASE}/items/${id}/revisions`)
  return handleResponse(response)
}

/** Field and link changes from one revision to another (same table). */
export async function compareRevisions(from: string, to: string): Promise<RevisionCompare> {
  const params = new URLSearchParams({ from, to })
  const response = await apiFetch(`${API_BASE}/items/compare?${params}`)
  return handleResponse(response)
}

// Baselines
export async function listBaselines(typeSlug?: string): Promise<BaselineSummary[]> {
  const params = typeSlug ? `?${new URLSearchParams({ type: typeSlug })}` : ''
  const response = await apiFetch(`${API_BASE}/baselines${params}`)
  return handleResponse(response)
}

export async function createBaseline(slug: string, data: CreateBaseline): Promise<BaselineSummary> {
  const response = await apiFetch(`${API_BASE}/item-types/${slug}/baselines`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(data),
  })
  return handleResponse(response)
}

/** One baseline across several whole tables (a product). */
export async function createMultiBaseline(data: CreateMultiBaseline): Promise<BaselineSummary> {
  const response = await apiFetch(`${API_BASE}/baselines`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(data),
  })
  return handleResponse(response)
}

export async function getBaseline(id: string): Promise<BaselineDetail> {
  const response = await apiFetch(`${API_BASE}/baselines/${id}`)
  return handleResponse(response)
}

export async function compareBaseline(id: string): Promise<BaselineCompare> {
  const response = await apiFetch(`${API_BASE}/baselines/${id}/compare`)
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

/**
 * Approve the current step of an In Review item; the last step releases it.
 * 403 when the acting user isn't a decider of the step, or submitted it.
 */
export async function approveItem(id: string, comment?: string): Promise<HydratedItem> {
  const response = await apiFetch(`${API_BASE}/items/${id}/approve`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ comment: comment || null }),
  })
  return handleResponse(response)
}

/** A revision's approval requests step by step, and what changed since the previous one. */
export async function getItemApproval(id: string): Promise<ItemApproval> {
  const response = await apiFetch(`${API_BASE}/items/${id}/approval`)
  return handleResponse(response)
}

export async function listApprovalFlows(): Promise<ApprovalFlow[]> {
  const response = await apiFetch(`${API_BASE}/approval-flows`)
  return handleResponse(response)
}

/** Replace a table's flow (approvers only). No steps = the default flow. */
export async function saveApprovalFlow(
  slug: string,
  steps: ApprovalFlowStepInput[],
  design?: string | null
): Promise<ApprovalFlow> {
  const response = await apiFetch(
    `${API_BASE}/item-types/${slug}/approval-flow${draftQs(design)}`,
    {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ steps }),
    }
  )
  return handleResponse(response)
}

// Notifications

export async function listNotifications(): Promise<NotificationList> {
  const response = await apiFetch(`${API_BASE}/notifications`)
  return handleResponse(response)
}

export async function markNotificationRead(id: string): Promise<void> {
  const response = await apiFetch(`${API_BASE}/notifications/${id}/read`, { method: 'POST' })
  if (!response.ok) throw await toApiError(response)
}

export async function markAllNotificationsRead(): Promise<void> {
  const response = await apiFetch(`${API_BASE}/notifications/read-all`, { method: 'POST' })
  if (!response.ok) throw await toApiError(response)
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
  if (filters.batch) params.set('batch', filters.batch)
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
  saveBlob(await response.blob(), `activity-${new Date().toISOString().slice(0, 10)}.csv`)
}

function saveBlob(blob: Blob, fileName: string) {
  const url = URL.createObjectURL(blob)
  const a = document.createElement('a')
  a.href = url
  a.download = fileName
  document.body.appendChild(a)
  a.click()
  a.remove()
  URL.revokeObjectURL(url)
}

// File attachments

/** One revision's files, oldest first. */
export async function listAttachments(itemId: string): Promise<Attachment[]> {
  const response = await apiFetch(`${API_BASE}/items/${itemId}/attachments`)
  return handleResponse(response)
}

/** Add a file to a Draft revision. The server checks its type and size. */
export async function uploadAttachment(itemId: string, file: File): Promise<Attachment> {
  const form = new FormData()
  form.append('file', file)
  const response = await apiFetch(`${API_BASE}/items/${itemId}/attachments`, {
    method: 'POST',
    body: form,
  })
  return handleResponse(response)
}

export async function deleteAttachment(id: string): Promise<void> {
  const response = await apiFetch(`${API_BASE}/attachments/${id}`, { method: 'DELETE' })
  if (!response.ok) {
    throw await toApiError(response)
  }
}

/**
 * A file's bytes as a Blob typed by the server. Fetched (not linked) so sign-in
 * headers go with it; previews show the blob, never the API URL.
 */
export async function fetchAttachmentBlob(attachment: Attachment): Promise<Blob> {
  const response = await apiFetch(`${API_BASE}/attachments/${attachment.id}/content`)
  if (!response.ok) {
    throw await toApiError(response)
  }
  const bytes = await response.arrayBuffer()
  return new Blob([bytes], { type: attachment.content_type })
}

export async function downloadAttachment(attachment: Attachment): Promise<void> {
  saveBlob(await fetchAttachmentBlob(attachment), attachment.filename)
}

// Spreadsheet import

/** Headers, first rows and guessed column types of an .xlsx/.csv file. */
export async function previewImport(file: File): Promise<ImportPreview> {
  const form = new FormData()
  form.append('file', file)
  const response = await apiFetch(`${API_BASE}/imports/preview`, { method: 'POST', body: form })
  return handleResponse(response)
}

function importForm(file: File, options: ImportOptions): FormData {
  const form = new FormData()
  form.append('options', JSON.stringify(options))
  form.append('file', file)
  return form
}

/** Check (dryRun) or import a file into a table. Only valid rows are saved. */
export async function runImport(
  slug: string,
  file: File,
  options: ImportOptions,
  dryRun: boolean
): Promise<ImportResult> {
  const response = await apiFetch(`${API_BASE}/item-types/${slug}/import?dry_run=${dryRun}`, {
    method: 'POST',
    body: importForm(file, options),
  })
  return handleResponse(response)
}

/** Download the problem rows (original columns + error) to fix and re-import. */
export async function downloadProblemRows(
  slug: string,
  file: File,
  options: ImportOptions
): Promise<void> {
  const response = await apiFetch(
    `${API_BASE}/item-types/${slug}/import?dry_run=true&format=problems_csv`,
    { method: 'POST', body: importForm(file, options) }
  )
  if (!response.ok) {
    throw await toApiError(response)
  }
  const base = file.name.replace(/\.[^.]+$/, '')
  saveBlob(await response.blob(), `${base}-problems.csv`)
}

// Data quality

export async function getQuality(): Promise<QualityReport> {
  const response = await apiFetch(`${API_BASE}/quality`)
  return handleResponse(response)
}

/** Ids of the records behind a dashboard count. */
export async function getIssueItems(
  slug: string,
  kind?: IssueKind | null,
  field?: string | null
): Promise<string[]> {
  const params = new URLSearchParams()
  if (kind) params.set('kind', kind)
  if (field) params.set('field', field)
  const response = await apiFetch(`${API_BASE}/quality/${slug}/items?${params}`)
  return handleResponse(response)
}

// Bulk edits

/** Save a pasted block: all rows or none. 422 details are keyed `"{row}.{field}"`. */
export async function bulkUpdateItems(
  slug: string,
  updates: BulkUpdateRow[]
): Promise<HydratedItem[]> {
  const response = await apiFetch(`${API_BASE}/item-types/${slug}/items/bulk`, {
    method: 'PATCH',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ updates }),
  })
  return handleResponse(response)
}

// Dashboards

/** A table's dashboard: summary counts and each saved chart with its data. */
export async function getDashboard(
  slug: string,
  filters: ChartFilter[] = [],
  draft?: string | null
): Promise<Dashboard> {
  const tz = Intl.DateTimeFormat().resolvedOptions().timeZone
  const params = new URLSearchParams({ tz })
  if (filters.length) params.set('filters', JSON.stringify(filters))
  if (draft) params.set('draft', draft)
  const response = await apiFetch(`${API_BASE}/item-types/${slug}/dashboard?${params}`)
  return handleResponse(response)
}

/** `?draft=<id>` for design endpoints, or nothing for live. */
function draftQs(draft?: string | null): string {
  return draft ? `?draft=${encodeURIComponent(draft)}` : ''
}

export async function createChart(
  slug: string,
  input: ChartInput,
  draft?: string | null
): Promise<DashboardChart> {
  const response = await apiFetch(
    `${API_BASE}/item-types/${slug}/dashboard/charts${draftQs(draft)}`,
    {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(input),
    }
  )
  return handleResponse(response)
}

export async function updateChart(
  slug: string,
  id: string,
  input: ChartInput,
  draft?: string | null
): Promise<DashboardChart> {
  const response = await apiFetch(
    `${API_BASE}/item-types/${slug}/dashboard/charts/${id}${draftQs(draft)}`,
    {
      method: 'PATCH',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(input),
    }
  )
  return handleResponse(response)
}

export async function deleteChart(slug: string, id: string, draft?: string | null): Promise<void> {
  const response = await apiFetch(
    `${API_BASE}/item-types/${slug}/dashboard/charts/${id}${draftQs(draft)}`,
    { method: 'DELETE' }
  )
  await handleResponse(response)
}

/** Ids of the current records in one bar, slice, stacked part or pivot cell. */
export async function getBucketRecords(slug: string, sel: ChartSelection): Promise<string[]> {
  const params = new URLSearchParams({ group_by: sel.group_by })
  if (sel.step) params.set('step', sel.step)
  if (sel.key !== null) params.set('key', sel.key)
  if (sel.split_by) {
    params.set('split_by', sel.split_by)
    if (sel.split_step) params.set('split_step', sel.split_step)
    if (sel.split_key != null) params.set('split_key', sel.split_key)
  }
  if (sel.filters?.length) params.set('filters', JSON.stringify(sel.filters))
  const response = await apiFetch(`${API_BASE}/item-types/${slug}/dashboard/records?${params}`)
  return handleResponse(response)
}

/** The data an unsaved chart would show (live preview, drill-down), with its tidied config. */
export async function previewChart(
  slug: string,
  input: { kind: ChartKind; config: ChartConfig },
  filters: ChartFilter[] = []
): Promise<{ config: ChartConfig; data: ChartData }> {
  const tz = Intl.DateTimeFormat().resolvedOptions().timeZone
  const params = new URLSearchParams({ tz })
  if (filters.length) params.set('filters', JSON.stringify(filters))
  const response = await apiFetch(`${API_BASE}/item-types/${slug}/dashboard/preview?${params}`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(input),
  })
  return handleResponse(response)
}

/** The values a column holds across current records, with counts, for picking filter values. */
export async function getColumnValues(
  slug: string,
  column: string
): Promise<{ key: string | null; label: string; count: number }[]> {
  const params = new URLSearchParams({ column })
  const response = await apiFetch(`${API_BASE}/item-types/${slug}/dashboard/values?${params}`)
  return handleResponse(response)
}

export async function reorderCharts(
  slug: string,
  chartIds: string[],
  draft?: string | null
): Promise<void> {
  const response = await apiFetch(
    `${API_BASE}/item-types/${slug}/dashboard/order${draftQs(draft)}`,
    {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ chart_ids: chartIds }),
    }
  )
  await handleResponse(response)
}

/** Records and links across every table; with `focus`, only those within `depth` hops. */
export async function getRelationshipGraph(
  focus?: string | null,
  depth?: number
): Promise<RelationshipGraph> {
  const params = new URLSearchParams()
  if (focus) params.set('focus', focus)
  if (focus && depth) params.set('depth', String(depth))
  const query = params.toString()
  const response = await apiFetch(`${API_BASE}/graph${query ? `?${query}` : ''}`)
  return handleResponse(response)
}

/** Everything a change to a record, or a Windchill change notice, reaches through links. */
export async function getImpact(
  source: { focus: string } | { changeNotice: string },
  depth?: number
): Promise<Impact> {
  const params = new URLSearchParams()
  if ('focus' in source) params.set('focus', source.focus)
  else params.set('change_notice', source.changeNotice)
  if (depth) params.set('depth', String(depth))
  const response = await apiFetch(`${API_BASE}/impact?${params}`)
  return handleResponse(response)
}

/** Change notices the Windchill copies refer to, newest first. */
export async function listChangeNotices(): Promise<ChangeNoticeSummary[]> {
  const response = await apiFetch(`${API_BASE}/impact/change-notices`)
  return handleResponse(response)
}

// Saved grid views: the acting person's named layouts of one table
export async function listViews(slug: string): Promise<SavedView[]> {
  const response = await apiFetch(`${API_BASE}/item-types/${slug}/views`)
  return handleResponse(response)
}

export async function createView(
  slug: string,
  data: { name: string; state: GridViewState }
): Promise<SavedView> {
  const response = await apiFetch(`${API_BASE}/item-types/${slug}/views`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(data),
  })
  return handleResponse(response)
}

export async function updateView(
  slug: string,
  id: string,
  data: { name?: string; state?: GridViewState }
): Promise<SavedView> {
  const response = await apiFetch(`${API_BASE}/item-types/${slug}/views/${id}`, {
    method: 'PATCH',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(data),
  })
  return handleResponse(response)
}

export async function deleteView(slug: string, id: string): Promise<void> {
  const response = await apiFetch(`${API_BASE}/item-types/${slug}/views/${id}`, {
    method: 'DELETE',
  })
  await handleResponse(response)
}

// Windchill references (read-only)

export async function getWindchillStatus(): Promise<WindchillStatus> {
  const response = await apiFetch(`${API_BASE}/windchill/status`)
  return handleResponse(response)
}

/** Live search in Windchill (numbers starting with, or names containing, the text). */
export async function searchWindchill(
  kind: WindchillKind,
  query: string,
  limit = 20
): Promise<WindchillHit[]> {
  const params = new URLSearchParams({ type: kind, q: query, limit: String(limit) })
  const response = await apiFetch(`${API_BASE}/windchill/search?${params}`)
  return handleResponse(response)
}

/** Reads one object from Windchill and returns the record that mirrors it here. */
export async function resolveWindchill(
  kind: WindchillKind,
  number: string
): Promise<WindchillResolved> {
  const response = await apiFetch(`${API_BASE}/windchill/resolve`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ type: kind, number }),
  })
  return handleResponse(response)
}

/** Starts a sync in the background; poll the status for its progress. */
export async function startWindchillSync(): Promise<{ run_id: string }> {
  const response = await apiFetch(`${API_BASE}/windchill/sync`, { method: 'POST' })
  return handleResponse(response)
}

// Scheduled Windchill pulls: whole sets copied in on every sync
export async function listWindchillPulls(): Promise<WindchillPull[]> {
  const response = await apiFetch(`${API_BASE}/windchill/pulls`)
  return handleResponse(response)
}

export async function createWindchillPull(data: WindchillPullInput): Promise<WindchillPull> {
  const response = await apiFetch(`${API_BASE}/windchill/pulls`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(data),
  })
  return handleResponse(response)
}

export async function updateWindchillPull(
  id: string,
  data: WindchillPullInput
): Promise<WindchillPull> {
  const response = await apiFetch(`${API_BASE}/windchill/pulls/${id}`, {
    method: 'PATCH',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(data),
  })
  return handleResponse(response)
}

export async function deleteWindchillPull(id: string): Promise<void> {
  const response = await apiFetch(`${API_BASE}/windchill/pulls/${id}`, { method: 'DELETE' })
  await handleResponse(response)
}

/** How many objects the conditions match in Windchill now (live, up to 500). */
export async function previewWindchillPull(
  data: WindchillPullInput
): Promise<WindchillPullPreview> {
  const response = await apiFetch(`${API_BASE}/windchill/pulls/preview`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(data),
  })
  return handleResponse(response)
}

export async function createWindchillColumn(
  slug: string,
  data: WindchillColumnInput,
  design?: string | null
): Promise<FieldDefinition[]> {
  const response = await apiFetch(
    `${API_BASE}/item-types/${slug}/windchill-columns${draftQs(design)}`,
    {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(data),
    }
  )
  return handleResponse(response)
}

// Conditional formatting: one shared, ordered rule list per table
export async function getFormatRules(slug: string, design?: string | null): Promise<FormatRules> {
  const response = await apiFetch(`${API_BASE}/item-types/${slug}/format-rules${draftQs(design)}`)
  return handleResponse(response)
}

export async function putFormatRules(
  slug: string,
  rules: FormatRule[],
  design?: string | null
): Promise<FormatRules> {
  const response = await apiFetch(`${API_BASE}/item-types/${slug}/format-rules${draftQs(design)}`, {
    method: 'PUT',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ rules }),
  })
  return handleResponse(response)
}

// Shared dashboards

export async function listSharedDashboards(): Promise<SharedDashboardInfo[]> {
  return handleResponse(await apiFetch(`${API_BASE}/dashboards`))
}

export async function createSharedDashboard(input: {
  name: string
  description?: string | null
}): Promise<SharedDashboardInfo> {
  return handleResponse(
    await apiFetch(`${API_BASE}/dashboards`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(input),
    })
  )
}

export async function getSharedDashboard(
  id: string,
  filters: ChartFilter[] = [],
  draft?: string | null
): Promise<SharedDashboard> {
  const tz = Intl.DateTimeFormat().resolvedOptions().timeZone
  const params = new URLSearchParams({ tz })
  if (filters.length) params.set('filters', JSON.stringify(filters))
  if (draft) params.set('draft', draft)
  return handleResponse(await apiFetch(`${API_BASE}/dashboards/${id}?${params}`))
}

/** Values a column holds across every table on a shared dashboard that has it. */
export async function getSharedColumnValues(
  id: string,
  column: string
): Promise<{ key: string | null; label: string; count: number }[]> {
  const params = new URLSearchParams({ column })
  return handleResponse(await apiFetch(`${API_BASE}/dashboards/${id}/values?${params}`))
}

export async function listReportSchedules(id: string): Promise<ReportSchedule[]> {
  return handleResponse(await apiFetch(`${API_BASE}/dashboards/${id}/schedules`))
}

export async function createReportSchedule(
  id: string,
  input: ReportScheduleInput
): Promise<ReportSchedule> {
  return handleResponse(
    await apiFetch(`${API_BASE}/dashboards/${id}/schedules`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(input),
    })
  )
}

export async function updateReportSchedule(
  id: string,
  scheduleId: string,
  input: ReportScheduleInput
): Promise<ReportSchedule> {
  return handleResponse(
    await apiFetch(`${API_BASE}/dashboards/${id}/schedules/${scheduleId}`, {
      method: 'PATCH',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(input),
    })
  )
}

export async function deleteReportSchedule(id: string, scheduleId: string): Promise<void> {
  await handleResponse(
    await apiFetch(`${API_BASE}/dashboards/${id}/schedules/${scheduleId}`, { method: 'DELETE' })
  )
}

export async function runReportSchedule(
  id: string,
  scheduleId: string
): Promise<ReportSnapshotInfo> {
  return handleResponse(
    await apiFetch(`${API_BASE}/dashboards/${id}/schedules/${scheduleId}/run`, { method: 'POST' })
  )
}

export async function listReportSnapshots(id: string): Promise<ReportSnapshotInfo[]> {
  return handleResponse(await apiFetch(`${API_BASE}/dashboards/${id}/snapshots`))
}

export async function createReportSnapshot(
  id: string,
  filters: ChartFilter[]
): Promise<ReportSnapshotInfo> {
  const timezone = Intl.DateTimeFormat().resolvedOptions().timeZone
  return handleResponse(
    await apiFetch(`${API_BASE}/dashboards/${id}/snapshots`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ filters, timezone }),
    })
  )
}

export async function getReportSnapshot(snapshotId: string): Promise<ReportSnapshot> {
  return handleResponse(await apiFetch(`${API_BASE}/snapshots/${snapshotId}`))
}

export async function deleteReportSnapshot(snapshotId: string): Promise<void> {
  await handleResponse(await apiFetch(`${API_BASE}/snapshots/${snapshotId}`, { method: 'DELETE' }))
}

export async function updateSharedDashboard(
  id: string,
  input: { name?: string; description?: string | null },
  draft?: string | null
): Promise<SharedDashboardInfo> {
  return handleResponse(
    await apiFetch(`${API_BASE}/dashboards/${id}${draftQs(draft)}`, {
      method: 'PATCH',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(input),
    })
  )
}

export async function deleteSharedDashboard(id: string): Promise<void> {
  await handleResponse(await apiFetch(`${API_BASE}/dashboards/${id}`, { method: 'DELETE' }))
}

export async function addSharedChart(
  id: string,
  input: ChartInput & { table: string },
  draft?: string | null
): Promise<DashboardChart> {
  return handleResponse(
    await apiFetch(`${API_BASE}/dashboards/${id}/charts${draftQs(draft)}`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(input),
    })
  )
}

export async function updateSharedChart(
  id: string,
  chartId: string,
  input: ChartInput,
  draft?: string | null
): Promise<DashboardChart> {
  return handleResponse(
    await apiFetch(`${API_BASE}/dashboards/${id}/charts/${chartId}${draftQs(draft)}`, {
      method: 'PATCH',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(input),
    })
  )
}

export async function deleteSharedChart(
  id: string,
  chartId: string,
  draft?: string | null
): Promise<void> {
  await handleResponse(
    await apiFetch(`${API_BASE}/dashboards/${id}/charts/${chartId}${draftQs(draft)}`, {
      method: 'DELETE',
    })
  )
}

export async function reorderSharedCharts(
  id: string,
  chartIds: string[],
  draft?: string | null
): Promise<void> {
  await handleResponse(
    await apiFetch(`${API_BASE}/dashboards/${id}/order${draftQs(draft)}`, {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ chart_ids: chartIds }),
    })
  )
}

/** Every saved version of a commentary block, newest first. */
export async function listNoteVersions(chartId: string): Promise<NoteVersion[]> {
  const response = await apiFetch(`${API_BASE}/dashboard-notes/${chartId}/versions`)
  return handleResponse(response)
}

// Design drafts: changes to dashboards (and table design) go through approval

/** Open (or resume) the acting person's draft of a table's Dashboard tab. */
export async function openTableDashboardDraft(slug: string): Promise<DraftInfo> {
  return handleResponse(
    await apiFetch(`${API_BASE}/item-types/${slug}/dashboard/draft`, { method: 'POST' })
  )
}

/** Open (or resume) the acting person's draft of a shared dashboard. */
export async function openSharedDashboardDraft(id: string): Promise<DraftInfo> {
  return handleResponse(await apiFetch(`${API_BASE}/dashboards/${id}/draft`, { method: 'POST' }))
}

export async function getDesignDraft(id: string): Promise<DesignDraftDetail> {
  return handleResponse(await apiFetch(`${API_BASE}/design-drafts/${id}`))
}

export async function listDesignDrafts(
  which: { mine?: boolean; waiting?: boolean } = {}
): Promise<DesignDraftSummary[]> {
  const params = new URLSearchParams()
  if (which.mine) params.set('mine', '1')
  if (which.waiting) params.set('waiting', '1')
  return handleResponse(await apiFetch(`${API_BASE}/design-drafts?${params}`))
}

async function draftAction(
  id: string,
  action: 'submit' | 'approve' | 'reject',
  body: Record<string, unknown>
): Promise<DesignDraftDetail> {
  return handleResponse(
    await apiFetch(`${API_BASE}/design-drafts/${id}/${action}`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
    })
  )
}

export const submitDesignDraft = (id: string, note?: string) =>
  draftAction(id, 'submit', { note: note || null })
export const approveDesignDraft = (id: string, comment?: string) =>
  draftAction(id, 'approve', { comment: comment || null })
export const rejectDesignDraft = (id: string, comment: string) =>
  draftAction(id, 'reject', { comment })

export async function discardDesignDraft(id: string): Promise<void> {
  await handleResponse(
    await apiFetch(`${API_BASE}/design-drafts/${id}/discard`, { method: 'POST' })
  )
}

export async function getDashboardOwner(
  id: string,
  draft?: string | null
): Promise<{ dashboard_id: string; owner: OwnerInfo | null }> {
  return handleResponse(await apiFetch(`${API_BASE}/dashboards/${id}/owner${draftQs(draft)}`))
}

export async function putDashboardOwner(
  id: string,
  owner: OwnerRef | null,
  draft?: string | null
): Promise<{ dashboard_id: string; owner: OwnerInfo | null }> {
  return handleResponse(
    await apiFetch(`${API_BASE}/dashboards/${id}/owner${draftQs(draft)}`, {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ owner }),
    })
  )
}

export async function getDashboardFlow(id: string, draft?: string | null): Promise<DashboardFlow> {
  return handleResponse(
    await apiFetch(`${API_BASE}/dashboards/${id}/approval-flow${draftQs(draft)}`)
  )
}

export async function putDashboardFlow(
  id: string,
  steps: ApprovalFlowStepInput[],
  draft?: string | null
): Promise<DashboardFlow> {
  return handleResponse(
    await apiFetch(`${API_BASE}/dashboards/${id}/approval-flow${draftQs(draft)}`, {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ steps }),
    })
  )
}
