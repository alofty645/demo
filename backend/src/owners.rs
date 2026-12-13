//! Owners and groups: who a record belongs to, and the people behind a group.
//!
//! An owner is one person or one group. A record's own owner wins, else its
//! table's owner, else whoever created the revision, so no record is ownerless.
//! Owners are metadata, not product data: changing one never bumps a record's
//! `updated_at`. Everything here runs on the caller's connection.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::{AppError, AppResult};
use crate::models::{Item, ItemType};

pub const KIND_USER: &str = "user";
pub const KIND_GROUP: &str = "group";

pub const SOURCE_RECORD: &str = "record";
pub const SOURCE_TABLE: &str = "table";
pub const SOURCE_CREATOR: &str = "creator";

/// An owner as a client names it: `{ kind: "user" | "group", id }`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnerRef {
    pub kind: OwnerKind,
    pub id: Uuid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OwnerKind {
    User,
    Group,
}

impl OwnerRef {
    /// From a pair of `owner_user_id` / `owner_group_id` columns.
    pub fn from_columns(user: Option<Uuid>, group: Option<Uuid>) -> Option<OwnerRef> {
        match (user, group) {
            (Some(id), _) => Some(OwnerRef {
                kind: OwnerKind::User,
                id,
            }),
            (None, Some(id)) => Some(OwnerRef {
                kind: OwnerKind::Group,
                id,
            }),
            (None, None) => None,
        }
    }

    /// The `(owner_user_id, owner_group_id)` column values.
    pub fn columns(owner: Option<OwnerRef>) -> (Option<Uuid>, Option<Uuid>) {
        match owner {
            Some(OwnerRef {
                kind: OwnerKind::User,
                id,
            }) => (Some(id), None),
            Some(OwnerRef {
                kind: OwnerKind::Group,
                id,
            }) => (None, Some(id)),
            None => (None, None),
        }
    }
}

/// An owner as the API shows it, with where it came from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OwnerView {
    pub kind: String,
    pub id: Uuid,
    pub name: String,
    /// `record` (set on the record), `table` (the table's owner) or `creator`
    pub source: String,
}

/// The record's own owner, else its table's, else the revision's creator.
pub fn effective_ref(item: &Item, item_type: &ItemType) -> Option<(OwnerRef, &'static str)> {
    if let Some(o) = OwnerRef::from_columns(item.owner_user_id, item.owner_group_id) {
        return Some((o, SOURCE_RECORD));
    }
    if let Some(o) = OwnerRef::from_columns(item_type.owner_user_id, item_type.owner_group_id) {
        return Some((o, SOURCE_TABLE));
    }
    item.created_by_id.map(|id| {
        (
            OwnerRef {
                kind: OwnerKind::User,
                id,
            },
            SOURCE_CREATOR,
        )
    })
}

/// The name of a person or group; `None` if it no longer exists.
pub async fn owner_name(conn: &mut PgConnection, owner: OwnerRef) -> AppResult<Option<String>> {
    let sql = match owner.kind {
        OwnerKind::User => "SELECT name FROM users WHERE id = $1",
        OwnerKind::Group => "SELECT name FROM groups WHERE id = $1",
    };
    Ok(sqlx::query_scalar(sql)
        .bind(owner.id)
        .fetch_optional(&mut *conn)
        .await?)
}

pub fn kind_str(kind: OwnerKind) -> &'static str {
    match kind {
        OwnerKind::User => KIND_USER,
        OwnerKind::Group => KIND_GROUP,
    }
}

/// The owner to show on a hydrated record.
pub async fn effective_owner(
    conn: &mut PgConnection,
    item: &Item,
    item_type: &ItemType,
) -> AppResult<Option<OwnerView>> {
    let Some((owner, source)) = effective_ref(item, item_type) else {
        return Ok(None);
    };
    let Some(name) = owner_name(conn, owner).await? else {
        return Ok(None);
    };
    Ok(Some(OwnerView {
        kind: kind_str(owner.kind).to_string(),
        id: owner.id,
        name,
        source: source.to_string(),
    }))
}

/// 422 under `field` unless the person or group exists.
pub async fn check_exists(conn: &mut PgConnection, owner: OwnerRef, field: &str) -> AppResult<()> {
    if owner_name(conn, owner).await?.is_none() {
        let what = match owner.kind {
            OwnerKind::User => "person",
            OwnerKind::Group => "group",
        };
        return Err(AppError::field(
            field,
            format!("Unknown {} {}", what, owner.id),
        ));
    }
    Ok(())
}

/// The groups a person is in.
pub async fn user_group_ids(conn: &mut PgConnection, user_id: Uuid) -> AppResult<Vec<Uuid>> {
    Ok(
        sqlx::query_scalar("SELECT group_id FROM group_members WHERE user_id = $1")
            .bind(user_id)
            .fetch_all(&mut *conn)
            .await?,
    )
}

/// Current members of these groups, by name, without repeats.
pub async fn group_member_ids(conn: &mut PgConnection, group_ids: &[Uuid]) -> AppResult<Vec<Uuid>> {
    if group_ids.is_empty() {
        return Ok(Vec::new());
    }
    Ok(sqlx::query_as::<_, (Uuid, String)>(
        r#"SELECT DISTINCT u.id, u.name FROM group_members m JOIN users u ON u.id = m.user_id
           WHERE m.group_id = ANY($1) ORDER BY u.name, u.id"#,
    )
    .bind(group_ids)
    .fetch_all(&mut *conn)
    .await?
    .into_iter()
    .map(|(id, _)| id)
    .collect())
}

/// The people to tell about each of these records: its effective owner, or
/// every member of the owning group.
pub async fn owner_recipients(
    conn: &mut PgConnection,
    item_ids: &[Uuid],
) -> AppResult<HashMap<Uuid, Vec<Uuid>>> {
    let rows: Vec<(Uuid, Option<Uuid>, Option<Uuid>)> = sqlx::query_as(&format!(
        r#"SELECT i.id, {user} AS owner_user, {group} AS owner_group
           FROM items i JOIN item_types t ON t.id = i.item_type_id
           WHERE i.id = ANY($1)"#,
        user = EFFECTIVE_USER_SQL,
        group = EFFECTIVE_GROUP_SQL,
    ))
    .bind(item_ids)
    .fetch_all(&mut *conn)
    .await?;
    let mut out = HashMap::new();
    for (item_id, user, group) in rows {
        let people = match (user, group) {
            (Some(u), _) => vec![u],
            (None, Some(g)) => group_member_ids(conn, &[g]).await?,
            (None, None) => Vec::new(),
        };
        out.insert(item_id, people);
    }
    Ok(out)
}

/// SQL for the effective owning person of `items i` joined to `item_types t`
/// (NULL when a group owns it).
pub const EFFECTIVE_USER_SQL: &str = "CASE \
     WHEN i.owner_user_id IS NOT NULL OR i.owner_group_id IS NOT NULL THEN i.owner_user_id \
     WHEN t.owner_user_id IS NOT NULL OR t.owner_group_id IS NOT NULL THEN t.owner_user_id \
     ELSE i.created_by_id END";

/// SQL for the effective owning group of `items i` joined to `item_types t`.
pub const EFFECTIVE_GROUP_SQL: &str = "CASE \
     WHEN i.owner_user_id IS NOT NULL OR i.owner_group_id IS NOT NULL THEN i.owner_group_id \
     WHEN t.owner_user_id IS NOT NULL OR t.owner_group_id IS NOT NULL THEN t.owner_group_id \
     END";

/// SQL condition: `items i` (joined to `item_types t`) is owned by person
/// `$1` directly or through one of the groups in `$2`.
pub fn owned_by_sql() -> String {
    format!(
        "(({}) = $1 OR ({}) = ANY($2))",
        EFFECTIVE_USER_SQL, EFFECTIVE_GROUP_SQL
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owner_ref_round_trips_columns() {
        let id = Uuid::from_u128(7);
        let group = OwnerRef {
            kind: OwnerKind::Group,
            id,
        };
        assert_eq!(OwnerRef::columns(Some(group)), (None, Some(id)));
        assert_eq!(OwnerRef::from_columns(None, Some(id)), Some(group));
        assert_eq!(OwnerRef::from_columns(None, None), None);
        let parsed: OwnerRef =
            serde_json::from_value(serde_json::json!({ "kind": "user", "id": id })).unwrap();
        assert_eq!(parsed.kind, OwnerKind::User);
    }
}
