use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::FromRow;
use uuid::Uuid;

// ============================================================================
// Item Types (Table Blueprints)
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct ItemType {
    pub id: Uuid,
    pub name: String,
    pub slug: String,
    pub code_prefix: String,
    pub description: Option<String>,
    pub icon: String,
    pub label_field_key: Option<String>,
    pub next_item_number: i32,
    pub is_external: bool,
    pub external_source: Option<String>,
    pub created_at: DateTime<Utc>,
    /// `auto` = generated codes (PRT-001); `user` = the team's own numbers.
    pub id_mode: String,
    /// Default owner of the table's records: one person or one group (or none)
    pub owner_user_id: Option<Uuid>,
    pub owner_group_id: Option<Uuid>,
}

pub const ID_MODE_AUTO: &str = "auto";
pub const ID_MODE_USER: &str = "user";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ItemTypeWithFields {
    #[serde(flatten)]
    pub item_type: ItemType,
    pub fields: Vec<FieldDefinition>,
    pub item_count: i64,
}

#[derive(Debug, Deserialize)]
pub struct CreateItemType {
    pub name: String,
    /// Required for `auto` tables; derived from the name when omitted on `user` tables.
    pub code_prefix: Option<String>,
    pub id_mode: Option<String>,
    pub description: Option<String>,
    pub icon: Option<String>,
    pub fields: Option<Vec<CreateFieldDefinition>>,
}

// ============================================================================
// Field Definitions (Custom Columns)
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct FieldDefinition {
    pub id: Uuid,
    pub item_type_id: Uuid,
    pub name: String,
    pub key: String,
    pub data_type: String,
    pub config: serde_json::Value,
    pub is_required: bool,
    pub display_order: i32,
}

impl FieldDefinition {
    /// Lookups and calculated columns are worked out on read, never stored.
    pub fn is_computed(&self) -> bool {
        self.data_type == "lookup" || self.data_type == "formula"
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateFieldDefinition {
    pub name: String,
    pub data_type: String,
    #[serde(default)]
    pub config: serde_json::Value,
    #[serde(default)]
    pub is_required: bool,
    pub display_order: Option<i32>,
}

/// PATCH body for a field: change its rules or required flag.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateFieldDefinition {
    pub config: Option<serde_json::Value>,
    pub is_required: Option<bool>,
}

/// A field plus how many existing records break its rules.
#[derive(Debug, Clone, Serialize)]
pub struct FieldWithViolations {
    #[serde(flatten)]
    pub field: FieldDefinition,
    pub violations: i64,
}

// ============================================================================
// Items (Records)
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct Item {
    pub id: Uuid,
    pub item_type_id: Uuid,
    pub item_code: String,
    pub revision: String,
    pub is_latest: bool,
    pub external_id: Option<String>,
    pub external_url: Option<String>,
    pub properties: serde_json::Value,
    pub search_text: String,
    pub created_by: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub lifecycle_state: String,
    pub classification: Option<String>,
    pub created_by_id: Option<Uuid>,
    /// The record's own owner, overriding its table's (at most one is set)
    pub owner_user_id: Option<Uuid>,
    pub owner_group_id: Option<Uuid>,
}

/// Column list matching `Item`'s `FromRow` field set.
pub const ITEM_COLUMNS: &str = "id, item_type_id, item_code, revision, is_latest, \
     external_id, external_url, properties, search_text, \
     created_by, created_at, updated_at, lifecycle_state, classification, \
     created_by_id, owner_user_id, owner_group_id";

/// Column list matching `ItemType`'s `FromRow` field set.
pub const ITEM_TYPE_COLUMNS: &str = "id, name, slug, code_prefix, description, icon, \
     label_field_key, next_item_number, is_external, external_source, created_at, id_mode, \
     owner_user_id, owner_group_id";

/// Column list matching `FieldDefinition`'s `FromRow` field set.
pub const FIELD_COLUMNS: &str =
    "id, item_type_id, name, key, data_type, config, is_required, display_order";

/// Column list matching `ItemLink`'s `FromRow` field set.
pub const LINK_COLUMNS: &str = "id, source_item_id, source_field_key, target_item_id, \
     pinned_target_revision, is_suspect, metadata, created_at, position";

pub const LIFECYCLE_DRAFT: &str = "Draft";
pub const LIFECYCLE_IN_REVIEW: &str = "InReview";
pub const LIFECYCLE_RELEASED: &str = "Released";
pub const LIFECYCLE_OBSOLETE: &str = "Obsolete";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HydratedItem {
    pub id: Uuid,
    pub item_code: String,
    pub revision: String,
    pub is_latest: bool,
    pub lifecycle_state: String,
    pub classification: Option<String>,
    pub label: String,
    pub properties: serde_json::Value,
    pub links: serde_json::Value,
    pub lookups: serde_json::Value,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// Records read from Windchill: its object id and the Windchill page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_url: Option<String>,
    /// Who owns the record: its own owner, its table's, or whoever created
    /// the revision
    #[serde(default)]
    pub owner: Option<crate::owners::OwnerView>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HydratedItemWithType {
    #[serde(flatten)]
    pub item: HydratedItem,
    pub item_type: ItemTypeInfo,
    pub revisions: Vec<RevisionInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ItemTypeInfo {
    pub name: String,
    pub slug: String,
    pub icon: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct RevisionInfo {
    pub id: Uuid,
    pub revision: String,
    pub is_latest: bool,
    pub lifecycle_state: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Deserialize)]
pub struct CreateItem {
    /// The record's ID, required when the table's `id_mode` is `user`.
    pub item_code: Option<String>,
    #[serde(default)]
    pub properties: serde_json::Value,
    #[serde(default)]
    pub links: serde_json::Value,
}

/// One row of a bulk (pasted) edit.
#[derive(Debug, Deserialize)]
pub struct BulkUpdateRow {
    pub id: Uuid,
    pub expected_updated_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub properties: serde_json::Value,
}

#[derive(Debug, Deserialize)]
pub struct BulkUpdate {
    pub updates: Vec<BulkUpdateRow>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateItem {
    pub properties: Option<serde_json::Value>,
    pub links: Option<serde_json::Value>,
    /// Omitted = unchanged, null = cleared, string = set
    #[serde(default, deserialize_with = "deserialize_some")]
    pub classification: Option<Option<String>>,
    /// The `updated_at` the client last saw. Required: a mismatch is a 409
    /// EDIT_CONFLICT so concurrent edits never silently overwrite each other.
    /// Optional here only so a missing value is reported as a 422 in our format.
    #[serde(default)]
    pub expected_updated_at: Option<chrono::DateTime<chrono::Utc>>,
}

fn deserialize_some<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

// ============================================================================
// Item Links (Graph Edges)
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct ItemLink {
    pub id: Uuid,
    pub source_item_id: Uuid,
    pub source_field_key: String,
    pub target_item_id: Uuid,
    pub pinned_target_revision: Option<String>,
    pub is_suspect: bool,
    pub metadata: serde_json::Value,
    pub created_at: DateTime<Utc>,
    pub position: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HydratedLink {
    pub link_id: Uuid,
    pub target_id: Uuid,
    pub target_item_code: String,
    pub target_revision: String,
    pub target_label: String,
    pub display_value: serde_json::Value,
    pub target_type_slug: String,
    pub is_suspect: bool,
    pub pinned_target_revision: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InboundLinkGroup {
    pub item_type: ItemTypeInfo,
    pub items: Vec<InboundLink>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InboundLink {
    pub link_id: Uuid,
    pub source_id: Uuid,
    pub source_item_code: String,
    pub source_revision: String,
    pub source_label: String,
    pub source_field_key: String,
    pub is_suspect: bool,
    pub pinned_target_revision: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ItemGraph {
    pub outbound: Vec<HydratedLink>,
    pub inbound: Vec<InboundLinkGroup>,
}

// ============================================================================
// Audit Logs
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct AuditLog {
    pub id: Uuid,
    pub item_id: Uuid,
    pub action: String,
    pub field_key: Option<String>,
    pub old_value: Option<serde_json::Value>,
    pub new_value: Option<serde_json::Value>,
    pub changed_by: String,
    pub changed_by_id: Option<Uuid>,
    pub changed_at: DateTime<Utc>,
    /// Submit note or reject reason
    pub comment: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditLogWithRevision {
    #[serde(flatten)]
    pub log: AuditLog,
    pub revision: String,
    /// For link rows: the linked record as "CODE Rev X".
    pub link_target: Option<String>,
}

// ============================================================================
// Outbox Events
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct OutboxEvent {
    pub id: Uuid,
    pub aggregate_type: String,
    pub aggregate_id: Uuid,
    pub event_type: String,
    pub payload: serde_json::Value,
    pub published_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

// ============================================================================
// Search
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchResult {
    pub id: Uuid,
    pub item_code: String,
    pub revision: String,
    pub label: String,
    pub item_type: ItemTypeInfo,
}

#[derive(Debug, Deserialize)]
pub struct SearchQuery {
    #[serde(default)]
    pub q: String,
    /// Only items of this table (slug). With a type, an empty query lists records.
    #[serde(rename = "type")]
    pub item_type: Option<String>,
    pub limit: Option<i64>,
}

// ============================================================================
// Activity log and approvals (Workstream C)
// ============================================================================

/// One row of the central activity log: an audit entry with its record and table.
#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct ActivityEntry {
    pub id: Uuid,
    pub changed_at: DateTime<Utc>,
    pub user_name: String,
    pub user_id: Option<Uuid>,
    pub action: String,
    pub item_id: Uuid,
    pub item_code: String,
    pub revision: String,
    pub type_slug: String,
    pub type_name: String,
    pub field_key: Option<String>,
    pub old_value: Option<serde_json::Value>,
    pub new_value: Option<serde_json::Value>,
    pub comment: Option<String>,
    /// For link rows: the linked record as "CODE Rev X", so nobody reads a raw id.
    #[sqlx(default)]
    pub link_target: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActivityPage {
    pub entries: Vec<ActivityEntry>,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub struct ActivityQuery {
    #[serde(rename = "type")]
    pub type_slug: Option<String>,
    pub item_code: Option<String>,
    pub user_id: Option<Uuid>,
    /// Comma-separated list, e.g. `SUBMIT,APPROVE`
    pub action: Option<String>,
    pub from: Option<DateTime<Utc>>,
    pub to: Option<DateTime<Utc>>,
    pub q: Option<String>,
    /// Only rows written by this spreadsheet import
    pub batch: Option<Uuid>,
    pub cursor: Option<String>,
    pub format: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub struct SubmitInput {
    pub note: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub struct ApproveInput {
    pub comment: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub struct RejectInput {
    pub comment: Option<String>,
}

/// A record waiting in the approvals inbox.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingApproval {
    pub item: HydratedItem,
    pub type_slug: String,
    pub type_name: String,
    pub submitted_by: String,
    pub submitted_by_id: Option<Uuid>,
    pub submitted_at: DateTime<Utc>,
    pub note: Option<String>,
    /// Current step of the flow, 1-based for display
    pub step_number: i32,
    pub step_count: i32,
    pub step_name: String,
    /// Who still has to approve the current step
    pub waiting_on: Vec<String>,
    /// The acting user can approve or reject now
    pub can_decide: bool,
}
