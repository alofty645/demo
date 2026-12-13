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
  id_mode: IdMode
  /** The table's default owner of its records (one person or one group) */
  owner_user_id?: string | null
  owner_group_id?: string | null
}

/** `auto` = generated codes (PRT-001); `user` = the team's own numbers. */
export type IdMode = 'auto' | 'user'

export interface FieldDefinition {
  id: string
  item_type_id: string
  name: string
  key: string
  data_type:
    | 'text'
    | 'number'
    | 'boolean'
    | 'enum'
    | 'unit_number'
    | 'record_link'
    | 'lookup'
    | 'date'
    | 'formula'
  config: FieldConfig
  is_required: boolean
  display_order: number
}

export interface FieldConfig {
  options?: string[]
  unit?: string
  target_item_type_id?: string
  display_field_key?: string
  // Column rules
  unique?: boolean
  min?: number | null
  max?: number | null
  pattern?: string | null
  pattern_hint?: string | null
  allow_multiple?: boolean
  // Lookup columns
  link_field_key?: string
  target_field_key?: string
  /** Rollups: summarise the linked records' values instead of listing them */
  aggregate?: 'sum' | 'avg' | 'min' | 'max' | 'count' | null
  // Calculated columns: expression over column keys, and the keys it reads
  expression?: string
  refs?: string[]
}

/** A field as returned by create/update, with how many records break its rules. */
export interface FieldWithViolations extends FieldDefinition {
  violations: number
}

export interface UpdateFieldDefinition {
  config?: FieldConfig
  is_required?: boolean
}

export interface ItemTypeWithFields extends ItemType {
  fields: FieldDefinition[]
  item_count: number
}

/** A table as `GET /api/item-types/{slug}` returns it: who has a table design
 * draft open, and with `?draft=` that draft's summary. */
export interface ItemTypeView extends ItemTypeWithFields {
  open_draft?: OpenDraftInfo | null
  draft?: DraftInfo
}

/** One published design change: what changed, who proposed and approved it. */
export interface DesignAuditRow {
  id: string
  draft_id: string | null
  target_kind: 'table' | 'table_dashboard' | 'dashboard'
  target_name: string
  type_slug: string | null
  dashboard_id: string | null
  element: string
  element_key: string | null
  element_name: string
  action: 'add' | 'change' | 'remove'
  before: unknown
  after: unknown
  proposed_by: string
  approved_by: string
  published_at: string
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
  /** Windchill references: the object's page in Windchill. */
  target_external_url?: string | null
  /** Set while the link is suspect because the Windchill object changed. */
  windchill_change?: WindchillChange | null
}

/** What changed in Windchill when a sync flagged a link suspect. */
export interface WindchillChange {
  number: string
  kind: WindchillKind
  changes: Record<string, { from: unknown; to: unknown }>
  at: string
}

export type LifecycleState = 'Draft' | 'InReview' | 'Released' | 'Obsolete'

export interface HydratedItem {
  id: string
  item_code: string
  revision: string
  is_latest: boolean
  /** Optional until the backend exposes it; treat missing as Draft. */
  lifecycle_state?: LifecycleState
  label: string
  properties: Record<string, unknown>
  /** One link for single-record fields, an ordered array for allow_multiple fields. */
  links: Record<string, HydratedLink | HydratedLink[]>
  /** Resolved lookup values keyed by lookup field key (newer backends only). */
  lookups?: Record<string, unknown>
  created_at: string
  updated_at: string
  /** Records read from Windchill: Windchill's object id and page. */
  external_id?: string
  external_url?: string
  /** The record's own owner, its table's, or whoever created the revision */
  owner?: OwnerView | null
}

// Owners and groups

export type OwnerKind = 'user' | 'group'

/** An owner as the client names it */
export interface OwnerRef {
  kind: OwnerKind
  id: string
}

/** An owner as the API shows it: `record` = set on the record, `table` = the table's owner */
export interface OwnerView extends OwnerRef {
  name: string
  source: 'record' | 'table' | 'creator'
}

export interface Group {
  id: string
  name: string
  description: string | null
  members: { id: string; name: string }[]
  created_at: string
  updated_at: string
}

export interface GroupInput {
  name?: string
  description?: string | null
  member_ids?: string[]
}

export interface TableOwner {
  slug: string
  owner: OwnerView | null
}

export type WorkProblemKind =
  'missing_required' | 'duplicate' | 'out_of_range' | 'pattern_mismatch' | 'obsolete_link'

export interface WorkItem {
  id: string
  item_code: string
  revision: string
  label: string
  lifecycle_state: LifecycleState
  type_slug: string
  type_name: string
  type_icon: string
  owner: OwnerView | null
  updated_at: string
  suspect_links: number
  problems: { field_key: string; field_name: string; kind: WorkProblemKind }[]
}

export interface MyWork {
  counts: {
    waiting: number
    design_waiting: number
    suspect: number
    problems: number
    in_progress: number
    owned: number
  }
  waiting: PendingApproval[]
  /** Design changes (dashboards, tables) the person can decide now */
  design_waiting: DesignDraftSummary[]
  suspect: WorkItem[]
  problems: WorkItem[]
  in_progress: WorkItem[]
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
  changed_by_id?: string | null
  changed_at: string
  revision: string
  /** Submit note or reject reason */
  comment?: string | null
  /** For link rows: the linked record as "CODE Rev X" */
  link_target?: string | null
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
  /** Required for auto tables; derived from the name for user-ID tables. */
  code_prefix?: string
  id_mode?: IdMode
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

/** A links payload value: one ID, a list of IDs (multi fields), or null to clear. */
export type LinkValue = string | string[] | null

export interface CreateItem {
  /** Required when the table's id_mode is `user`. */
  item_code?: string
  properties?: Record<string, unknown>
  links?: Record<string, LinkValue>
}

export interface UpdateItem {
  properties?: Record<string, unknown>
  links?: Record<string, LinkValue>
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

// Activity log and approvals

export interface ActivityEntry {
  id: string
  changed_at: string
  user_name: string
  user_id: string | null
  action: string
  item_id: string
  item_code: string
  revision: string
  type_slug: string
  type_name: string
  field_key: string | null
  old_value: unknown
  new_value: unknown
  comment: string | null
  /** For link rows: the linked record as "CODE Rev X" */
  link_target: string | null
}

export interface ActivityPage {
  entries: ActivityEntry[]
  next_cursor: string | null
}

export interface ActivityFilters {
  type?: string
  item_code?: string
  user_id?: string
  /** Action codes, sent comma-separated */
  action?: string[]
  /** ISO timestamps; `to` is exclusive */
  from?: string
  to?: string
  q?: string
  /** Only rows written by this spreadsheet import */
  batch?: string
}

export interface PendingApproval {
  item: HydratedItem
  type_slug: string
  type_name: string
  submitted_by: string
  submitted_by_id: string | null
  submitted_at: string
  note: string | null
  /** Current step of the record's approval flow (1-based) */
  step_number: number
  step_count: number
  step_name: string
  /** Who still has to approve the current step */
  waiting_on: string[]
  /** The acting user can approve or reject it now */
  can_decide: boolean
}

// Approval flows

export type StepRule = 'any' | 'all'

export interface Person {
  id: string
  name: string
}

export interface ApprovalFlowStep {
  name: string
  rule: StepRule
  /** Named approvers; with no groups either, anyone with the Approver role */
  approver_ids: string[]
  /** Groups whose members decide the step */
  group_ids: string[]
  groups: Person[]
  /** Who decides: named approvers and group members, or every Approver when nobody is named */
  approvers: Person[]
}

export interface ApprovalFlow {
  type_slug: string
  type_name: string
  type_icon: string
  /** No steps configured: one step, any approver */
  is_default: boolean
  steps: ApprovalFlowStep[]
  /** Records waiting now; they keep the flow they were submitted with */
  in_review: number
  updated_at: string | null
  updated_by: string | null
}

export interface ApprovalFlowStepInput {
  name: string
  rule: StepRule
  approver_ids: string[]
  group_ids: string[]
}

export type StepStatus = 'approved' | 'current' | 'rejected' | 'waiting' | 'not_reached'

export interface ApprovalDecision {
  step: number
  user_id: string
  user_name: string
  decision: 'approve' | 'reject'
  comment: string | null
  decided_at: string
}

export interface ApprovalStepView {
  name: string
  rule: StepRule
  anyone_with_role: boolean
  approvers: Person[]
  status: StepStatus
  decisions: ApprovalDecision[]
}

export interface ApprovalRequestView {
  id: string
  status: 'pending' | 'approved' | 'rejected'
  submitted_by: string
  submitted_by_id: string | null
  submitted_at: string
  note: string | null
  closed_at: string | null
  current_step: number
  steps: ApprovalStepView[]
}

export interface ItemApproval {
  item: RevisionRef
  type_slug: string
  type_name: string
  /** Newest first */
  requests: ApprovalRequestView[]
  can_decide: boolean
  decide_blocker: string | null
  diff: {
    /** The previous revision; null for a first revision (everything is new) */
    against: RevisionRef | null
    changes: FieldChange[]
    column_count: number
  }
}

// Notifications

export type NotificationKind =
  'approval_waiting' | 'approval_progress' | 'approved' | 'rejected' | 'suspect' | 'report_ready'

export interface AppNotification {
  id: string
  kind: NotificationKind
  title: string
  body: string | null
  actor_name: string | null
  item_id: string | null
  type_slug: string | null
  /** A kept report (`report_ready`) and its dashboard */
  snapshot_id: string | null
  dashboard_id: string | null
  /** A design draft to review, or one that was decided */
  draft_id: string | null
  created_at: string
  read_at: string | null
}

export interface NotificationList {
  unread_count: number
  notifications: AppNotification[]
}

// Spreadsheet import

export type GuessedType = 'text' | 'number' | 'boolean' | 'enum' | 'date'

export interface ImportPreview {
  headers: string[]
  sample_rows: unknown[][]
  row_count: number
  guessed_types: Record<string, GuessedType>
  enum_options: Record<string, string[]>
}

export interface ImportOptions {
  id_column: string | null
  /** Spreadsheet column → field key; null = ignore */
  mapping: Record<string, string | null>
  update_existing: boolean
}

export type ImportRowStatus = 'ok' | 'error' | 'duplicate' | 'updated'

export interface ImportRowResult {
  row_number: number
  status: ImportRowStatus
  item_code: string | null
  /** field key (or `item_code`) → message */
  errors: Record<string, string>
}

export interface ImportResult {
  batch_id: string
  summary: { ok: number; error: number; duplicate: number; updated: number }
  rows: ImportRowResult[]
}

// Data quality

export type IssueKind =
  'missing_required' | 'duplicate' | 'out_of_range' | 'pattern_mismatch' | 'obsolete_link'

export interface TableQuality {
  slug: string
  name: string
  icon: string
  record_count: number
  clean_pct: number
  counts: Record<IssueKind, number>
}

export interface QualityReport {
  overall_clean_pct: number
  tables: TableQuality[]
}

// Bulk (pasted) edits

export interface BulkUpdateRow {
  id: string
  expected_updated_at: string
  properties: Record<string, unknown>
}

// Per-table dashboards

export type ChartKind =
  | 'bar'
  | 'pie'
  | 'table'
  | 'trend'
  | 'scatter'
  | 'kpi'
  | 'line'
  /** Values at the end of each day, rebuilt from the activity log */
  | 'history'
  /** Commentary: text with live values and a red/amber/green flag */
  | 'note'
export type ChartMeasure = 'count' | 'sum' | 'avg' | 'min' | 'max'
export type DateStep = 'day' | 'week' | 'month' | 'quarter' | 'year'
export type ProgressSeries = 'created' | 'submitted' | 'released'

/**
 * Narrows the records a chart counts. `values` keeps records with any of those
 * bucket keys (null = blank; date keys are the first day of `step`);
 * `min`/`max` keep numbers or ISO dates in range, both ends included.
 */
export interface ChartFilter {
  column: string
  step?: DateStep
  values?: (string | null)[]
  min?: number | string
  max?: number | string
}

/** Config of bar, pie, table and trend charts. `group_by` is a column key or `lifecycle_state`. */
export interface GroupedChartConfig {
  group_by: string
  step?: DateStep
  split_by?: string
  split_step?: DateStep
  measure?: ChartMeasure
  value_field?: string
  /** trend only */
  cumulative?: boolean
  filters?: ChartFilter[]
}

export interface ScatterChartConfig {
  x_field: string
  y_field: string
  color_by?: string
  color_step?: DateStep
  filters?: ChartFilter[]
}

export interface KpiChartConfig {
  measure?: ChartMeasure
  value_field?: string
  filters?: ChartFilter[]
}

export interface ProgressChartConfig {
  series: ProgressSeries[]
  cumulative?: boolean
}

export type RagColor = 'red' | 'amber' | 'green'
export type RagOperator = 'lt' | 'lte' | 'gt' | 'gte' | 'eq' | 'ne'
export type NoteMeasure = ChartMeasure | 'percent'

/** One live value a commentary block uses as `{name}` in its text. */
export interface NoteValue {
  name: string
  /** Table slug the value counts */
  table: string
  measure: NoteMeasure
  value_field?: string
  filters?: ChartFilter[]
  /** percent only: the records it is a share of (default all) */
  of_filters?: ChartFilter[]
  /** Decimals shown, 0-3 */
  places?: number
}

export interface RagRule {
  value: string
  operator: RagOperator
  threshold: number
  color: RagColor
}

export interface NoteConfig {
  text: string
  values: NoteValue[]
  rag_rules?: RagRule[]
  default_color?: RagColor | null
}

export type ChartConfig =
  GroupedChartConfig | ScatterChartConfig | KpiChartConfig | ProgressChartConfig | NoteConfig

export interface ChartInput {
  title: string
  kind: ChartKind
  config: ChartConfig
}

export interface DashboardChart extends ChartInput {
  id: string
  item_type_id: string
  position: number
  created_at: string
  updated_at: string
  /** In a draft: the live chart this copies (absent = added by the draft) */
  source_chart_id?: string
}

export interface ChartPart {
  count: number
  value: number | null
}

export interface ChartBucket {
  key: string | null
  label: string
  count: number
  value: number | null
  /** One per series when the chart is split */
  parts?: ChartPart[]
}

export interface ChartDimension {
  name: string
  kind: 'text' | 'choice' | 'yes/no' | 'link' | 'lifecycle' | 'number' | 'date'
  step: DateStep | null
}

export interface GroupedChartData {
  measure: ChartMeasure
  value_field: string | null
  unit: string | null
  records: number
  group: ChartDimension
  buckets: ChartBucket[]
  split?: ChartDimension
  series?: { key: string | null; label: string }[]
}

export interface ScatterPoint {
  id: string
  code: string
  label: string
  x: number | string
  y: number | string
  group: string | null
}

export interface ScatterChartData {
  x: { name: string; kind: string; unit: string | null }
  y: { name: string; kind: string; unit: string | null }
  color: string | null
  series: { key: string | null; label: string }[] | null
  points: ScatterPoint[]
  records: number
  plotted: number
  truncated: boolean
}

export interface KpiChartData {
  measure: ChartMeasure
  value_field: string | null
  unit: string | null
  records: number
  value: number | null
}

export interface ProgressChartData {
  cumulative: boolean
  dates: string[]
  series: { key: ProgressSeries; label: string; values: number[] }[]
}

export interface ChartProblem {
  problem: string
}

export type NoteValueData =
  { value: number | null; unit: string | null; records: number; display: string } | ChartProblem

export interface NoteData {
  values: Record<string, NoteValueData>
  /** null when no rule matched and there is no default colour */
  rag: { color: RagColor; rule: number | null } | null
  updated_by: string | null
  updated_at: string | null
}

export interface NoteVersion {
  title: string
  text: string
  saved_by: string
  saved_at: string
}

export type ChartData =
  GroupedChartData | ScatterChartData | KpiChartData | ProgressChartData | NoteData | ChartProblem

export interface DashboardChartWithData extends DashboardChart {
  data: ChartData
}

export interface Dashboard {
  summary: {
    records: number
    draft: number
    in_review: number
    released: number
    clean_pct: number
  }
  charts: DashboardChartWithData[]
  /** With `?draft=`: the draft shown */
  draft?: DraftInfo
  /** Someone's open draft of this dashboard (live view only) */
  open_draft?: OpenDraftInfo
}

/** The records behind one bar, slice, stacked part or pivot cell. */
export interface ChartSelection {
  group_by: string
  step?: DateStep
  key: string | null
  split_by?: string
  split_step?: DateStep
  split_key?: string | null
  filters?: ChartFilter[]
}

// Revision history and baselines

/** One link target as a snapshot saw it. */
export interface LinkRef {
  target_id: string
  item_code: string
  revision: string
  label: string
}

/** A column that differs: stored values for `field`, LinkRef[] for `link`. */
export interface FieldChange {
  key: string
  name: string
  kind: 'field' | 'link'
  before: unknown
  after: unknown
}

export interface RevisionHistoryEntry {
  id: string
  revision: string
  lifecycle_state: LifecycleState
  is_latest: boolean
  created_at: string
  created_by: string
  released_at: string | null
  released_by: string | null
  updated_at: string
  /** Columns changed from the previous revision; null for the first */
  changes_from_previous: number | null
}

export interface RevisionRef {
  id: string
  item_code: string
  revision: string
  lifecycle_state: LifecycleState
  label: string
}

export interface RevisionCompare {
  from: RevisionRef
  to: RevisionRef
  changes: FieldChange[]
}

export interface BaselineTable {
  slug: string
  name: string
  icon: string
  record_count: number
}

export interface BaselineSummary {
  id: string
  name: string
  description: string | null
  /** table: one whole table; selection: records picked from one table; tables: several whole tables */
  scope: 'table' | 'selection' | 'tables'
  /** The one table; null for a multi-table baseline */
  type_slug: string | null
  type_name: string | null
  type_icon: string | null
  /** Every table in the baseline, by name */
  tables: BaselineTable[]
  record_count: number
  created_by: string
  created_by_id: string | null
  created_at: string
}

export interface BaselineEntry {
  item_id: string
  type_slug: string
  item_code: string
  revision: string
  lifecycle_state: LifecycleState
  label: string
  properties: Record<string, unknown>
  links: Record<string, LinkRef[]>
}

export interface BaselineDetail extends BaselineSummary {
  /** Each table's columns today */
  columns: { slug: string; fields: FieldDefinition[] }[]
  entries: BaselineEntry[]
}

export type BaselineRowStatus = 'changed' | 'added' | 'removed' | 'unchanged'

export interface BaselineRecordRef {
  item_id: string
  revision: string
  lifecycle_state: LifecycleState
}

export interface BaselineCompareRow {
  type_slug: string
  type_name: string
  item_code: string
  label: string
  status: BaselineRowStatus
  baseline: BaselineRecordRef | null
  current: BaselineRecordRef | null
  changes: FieldChange[]
}

export interface BaselineCompare {
  baseline: BaselineSummary
  counts: Record<BaselineRowStatus, number>
  /** Per table, in the order rows are grouped */
  tables: { slug: string; name: string; icon: string; counts: Record<BaselineRowStatus, number> }[]
  rows: BaselineCompareRow[]
}

export interface CreateBaseline {
  name: string
  description?: string
  /** Omit for the whole table at its latest revisions */
  item_ids?: string[]
}

export interface CreateMultiBaseline {
  name: string
  description?: string
  /** Table slugs, each frozen whole */
  tables: string[]
}

// Relationship map (GET /api/graph)

export interface GraphTable {
  slug: string
  name: string
  icon: string
  record_count: number
}

export interface GraphNode {
  id: string
  item_code: string
  revision: string
  label: string
  lifecycle_state: LifecycleState
  type_slug: string
  /** Hops from the focus record; null on the whole-product map */
  distance: number | null
  suspect_links: number
}

export interface GraphEdge {
  id: string
  source: string
  target: string
  field_key: string
  field_name: string
  is_suspect: boolean
  pinned_target_revision: string | null
}

export interface RelationshipGraph {
  focus: string | null
  depth: number | null
  tables: GraphTable[]
  nodes: GraphNode[]
  edges: GraphEdge[]
  suspect_count: number
  truncated: boolean
}

// Saved grid views (each person's own, per table)

/** A grid layout as the browser saves it; the server stores it as-is. */
export interface GridViewState {
  version: 1
  /** AG Grid column state: order, width, hidden, pinned, sort */
  columns: {
    colId: string
    width?: number
    flex?: number | null
    hide?: boolean | null
    pinned?: 'left' | 'right' | boolean | null
    sort?: 'asc' | 'desc' | null
    sortIndex?: number | null
  }[]
  /** AG Grid filter model, keyed by column id */
  filter: Record<string, unknown>
  /** Column the rows are grouped by (with subtotals), if any */
  groupBy?: string | null
}

export interface SavedView {
  id: string
  name: string
  state: GridViewState
  created_at: string
  updated_at: string
}

// Windchill references (read-only)

export type WindchillKind = 'part' | 'document' | 'change_notice'

export interface WindchillHit {
  kind: WindchillKind
  number: string
  name: string
  revision: string
  state: string
  url: string | null
  /** The record that mirrors it here, when one exists */
  item_id: string | null
}

export interface WindchillResolved extends WindchillHit {
  item_id: string
  created: boolean
}

export interface WindchillSyncRun {
  id: string
  trigger: 'schedule' | 'manual'
  started_by: string
  started_at: string
  finished_at: string | null
  status: 'running' | 'ok' | 'partial' | 'failed'
  checked: number
  changed: number
  /** Objects copied in for the first time by scheduled pulls */
  added: number
  flagged_links: number
  missing: number
  errors: number
  message: string | null
  details: {
    changed?: {
      kind: WindchillKind
      number: string
      item_id: string
      fields: { key: string; from: unknown; to: unknown }[]
      flagged_links: number
    }[]
    missing?: { kind: WindchillKind; number: string }[]
  }
}

export interface WindchillStatus {
  enabled: boolean
  server: string | null
  sync_minutes: number | null
  running: boolean
  last_run: WindchillSyncRun | null
  recent_runs: WindchillSyncRun[]
  tables: { kind: WindchillKind; slug: string; name: string; record_count: number }[]
}

/** A whole Windchill set copied in on every sync (read-only). */
export interface WindchillPull {
  id: string
  name: string
  type: WindchillKind
  number_prefix: string | null
  name_contains: string | null
  /** Windchill lifecycle state key, e.g. RELEASED */
  state: string | null
  max_objects: number
  enabled: boolean
  last_run_at: string | null
  last_found: number | null
  last_added: number | null
  last_error: string | null
  created_by: string | null
  created_at: string
  updated_at: string
}

export interface WindchillPullInput {
  name?: string
  type?: WindchillKind
  number_prefix?: string | null
  name_contains?: string | null
  state?: string | null
  max_objects?: number
  enabled?: boolean
}

export interface WindchillPullPreview {
  count: number
  more: boolean
  examples: { number: string; name: string; revision: string; state: string }[]
}

export interface WindchillColumnInput {
  name: string
  type: WindchillKind
  show: string[]
  allow_multiple?: boolean
}

// Conditional formatting (shared per table)

export type FormatOperator =
  'lt' | 'lte' | 'gt' | 'gte' | 'eq' | 'ne' | 'contains' | 'blank' | 'not_blank'

export type FormatColor = 'red' | 'amber' | 'green' | 'blue' | 'purple' | 'grey'

export interface FormatRule {
  field_key: string
  operator: FormatOperator
  /** A number, ISO date, text or yes/no; absent when comparing with another column */
  value?: string | number | boolean | null
  /** Another column of the same record to compare with */
  compare_to?: string | null
  color: FormatColor
  apply_to: 'cell' | 'row'
}

export interface FormatRules {
  rules: FormatRule[]
  updated_at: string | null
}

// Shared dashboards (charts from several tables)

export interface TableRef {
  slug: string
  name: string
  icon: string
}

export interface SharedDashboardInfo {
  id: string
  name: string
  description: string | null
  owner: OwnerInfo | null
  chart_count: number
  tables: TableRef[]
  created_by: string | null
  created_at: string
  updated_at: string
}

export interface SharedChartWithData extends DashboardChartWithData {
  type_slug: string
  type_name: string
  type_icon: string
  /** The dashboard filters this chart's table applies */
  filters: ChartFilter[]
  /** Columns of dashboard filters this chart's table doesn't have */
  skipped_filters: string[]
}

export interface SharedDashboard extends SharedDashboardInfo {
  /** The dashboard filters asked for */
  filters: ChartFilter[]
  charts: SharedChartWithData[]
  draft?: DraftInfo
  open_draft?: OpenDraftInfo
}

// Scheduled reports

export type ReportFrequency = 'daily' | 'weekdays' | 'weekly' | 'monthly'

export interface ReportSchedule {
  id: string
  dashboard_id: string
  name: string
  frequency: ReportFrequency
  /** "HH:MM", local to `timezone` */
  time_of_day: string
  /** ISO weekday, 1 = Monday (weekly) */
  weekday: number | null
  /** 1..28 (monthly) */
  day_of_month: number | null
  timezone: string
  filters: ChartFilter[]
  recipients: string[]
  enabled: boolean
  next_run_at: string | null
  last_run_at: string | null
  last_error: string | null
  created_by: string | null
  created_at: string
  updated_at: string
}

export interface ReportScheduleInput {
  name?: string
  frequency?: ReportFrequency
  time_of_day?: string
  weekday?: number | null
  day_of_month?: number | null
  timezone?: string
  filters?: ChartFilter[]
  recipients?: string[]
  enabled?: boolean
}

export interface ReportSnapshotInfo {
  id: string
  dashboard_id: string
  schedule_id: string | null
  schedule_name: string | null
  title: string
  filters: ChartFilter[]
  timezone: string
  delivery: 'off' | 'sent' | 'failed'
  delivery_note: string | null
  /** Who kept it; null when the scheduler took it */
  created_by: string | null
  created_at: string
}

export interface ReportSnapshot extends ReportSnapshotInfo {
  content: SharedDashboard
}

// File attachments (one revision's files)

/** How the browser can show a file: inline image, PDF, text, or download only. */
export type AttachmentPreview = 'image' | 'pdf' | 'text' | 'none'

export interface Attachment {
  id: string
  item_id: string
  filename: string
  content_type: string
  preview: AttachmentPreview
  size_bytes: number
  sha256: string
  uploaded_by: string
  uploaded_by_id: string | null
  uploaded_at: string
}

// Impact view (GET /api/impact): what a change reaches through links

export interface ImpactVia {
  link_id: string
  /** The record this one links to, one hop nearer the change */
  target_id: string
  target_code: string
  field_name: string
  is_suspect: boolean
  pinned_target_revision: string | null
}

export interface ImpactRecord {
  id: string
  item_code: string
  revision: string
  label: string
  lifecycle_state: LifecycleState
  type_slug: string
  type_name: string
  is_external: boolean
  external_url: string | null
  /** Links back from the change; 0 = changed itself */
  distance: number
  via: ImpactVia | null
  /** Records nearer the change this one links to (1 = a single path) */
  via_count: number
  /** Item codes from the change to this record, not including it */
  path: string[]
}

export interface ImpactTable {
  slug: string
  name: string
  icon: string
  is_external: boolean
  count: number
}

export interface Impact {
  source: {
    kind: 'record' | 'change_notice'
    number: string | null
    record: ImpactRecord | null
  }
  changed: ImpactRecord[]
  records: ImpactRecord[]
  tables: ImpactTable[]
  counts: {
    total: number
    released: number
    in_review: number
    draft: number
    suspect: number
    by_distance: number[]
  }
  depth: number
  truncated: boolean
}

export interface ChangeNoticeSummary {
  number: string
  name: string | null
  record_id: string | null
  /** Windchill records whose latest change notice this is */
  changed_count: number
  /** The first few of them */
  changed: { code: string; name: string | null }[]
}

// Design drafts

/** An owner by name (dashboards) */
export interface OwnerInfo extends OwnerRef {
  name: string | null
}

export type DraftState = 'draft' | 'in_review' | 'published' | 'discarded'
export type DesignTargetKind = 'table' | 'table_dashboard' | 'dashboard'

export interface DraftInfo {
  id: string
  state: DraftState
  author: string
  author_id: string | null
  reject_comment: string | null
  rejected_by: string | null
  changes: number
}

export interface OpenDraftInfo {
  id: string
  state: DraftState
  author: string
  author_id: string | null
}

export interface DesignTarget {
  kind: DesignTargetKind
  name: string
  slug: string | null
  icon: string | null
  dashboard_id: string | null
}

export interface DesignChange {
  element: 'chart' | 'note' | 'order' | 'name' | 'description' | 'owner' | 'flow' | string
  key: string | null
  name: string
  action: 'add' | 'change' | 'remove'
  before: unknown
  after: unknown
}

export interface DesignDraft {
  id: string
  target_kind: DesignTargetKind
  item_type_id: string | null
  dashboard_id: string | null
  state: DraftState
  note: string | null
  reject_comment: string | null
  rejected_by: string | null
  created_by: string
  created_by_id: string | null
  created_at: string
  updated_at: string
  submitted_at: string | null
  closed_at: string | null
  current_step: number
}

export interface DesignDraftDetail {
  draft: DesignDraft
  target: DesignTarget
  steps: ApprovalFlowStep[]
  decisions: ApprovalDecision[]
  can_decide: boolean
  decide_blocker: string | null
  waiting_on: string[]
  changes: DesignChange[]
}

export interface DesignDraftSummary {
  id: string
  state: DraftState
  target: DesignTarget
  author: string
  author_id: string | null
  note: string | null
  reject_comment: string | null
  rejected_by: string | null
  step_name: string | null
  step_number: number
  step_count: number
  changes: number
  can_decide: boolean
  submitted_at: string | null
  updated_at: string
}

export interface DashboardFlow {
  dashboard_id: string
  is_default: boolean
  steps: ApprovalFlowStep[]
}
