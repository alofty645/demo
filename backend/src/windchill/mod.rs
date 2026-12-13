//! Windchill references: read-only links from the app's records to Windchill
//! parts, documents and change notices, kept up to date by a sync.
//!
//! Windchill stays the master. Each Windchill object a record refers to is
//! mirrored as a read-only record in a Windchill table (`item_types.is_external`,
//! `external_source = 'windchill:<kind>'`), and records refer to it through an
//! ordinary `record_link`. So lookups (revision, state...), dashboards,
//! baselines, the relationship map and suspect links work on Windchill data
//! with no special cases. A sync re-reads every mirrored object; when its
//! revision or state changed, the links that point at it become suspect.
//!
//! Off unless `WINDCHILL_URL` is set (`config.rs`). IT's setup guide is
//! `docs/windchill-setup.md`; a stand-in server for demos and tests is `mock.rs`.

pub mod client;
pub mod config;
pub mod mirror;
pub mod mock;
pub mod pulls;
pub mod sync;

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use crate::error::{AppError, AppResult};
use crate::models::{ItemType, ITEM_TYPE_COLUMNS};

pub use client::{WcError, WcObject, WindchillClient};
pub use config::WindchillConfig;

/// The Windchill object types the app can refer to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObjectKind {
    Part,
    Document,
    ChangeNotice,
}

impl ObjectKind {
    pub const ALL: [ObjectKind; 3] = [
        ObjectKind::Part,
        ObjectKind::Document,
        ObjectKind::ChangeNotice,
    ];

    pub fn key(self) -> &'static str {
        match self {
            ObjectKind::Part => "part",
            ObjectKind::Document => "document",
            ObjectKind::ChangeNotice => "change_notice",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.key() == key)
    }

    /// `item_types.external_source` of this kind's Windchill table.
    pub fn source(self) -> &'static str {
        match self {
            ObjectKind::Part => "windchill:part",
            ObjectKind::Document => "windchill:document",
            ObjectKind::ChangeNotice => "windchill:change_notice",
        }
    }

    pub fn from_source(source: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.source() == source)
    }

    /// WRS entity set, relative to the OData root.
    pub fn entity_set(self) -> &'static str {
        match self {
            ObjectKind::Part => "ProdMgmt/Parts",
            ObjectKind::Document => "DocMgmt/Documents",
            ObjectKind::ChangeNotice => "ChangeMgmt/ChangeNotices",
        }
    }

    /// Singular, for messages ("No Windchill part numbered X").
    pub fn noun(self) -> &'static str {
        match self {
            ObjectKind::Part => "part",
            ObjectKind::Document => "document",
            ObjectKind::ChangeNotice => "change notice",
        }
    }

    fn table(
        self,
    ) -> (
        &'static str,
        &'static str,
        &'static str,
        &'static str,
        &'static str,
    ) {
        // (name, slug, code prefix, icon, description)
        match self {
            ObjectKind::Part => (
                "Windchill Parts",
                "windchill-parts",
                "WCPART",
                "box",
                "Parts read from Windchill. Windchill is the master; change them there.",
            ),
            ObjectKind::Document => (
                "Windchill Documents",
                "windchill-documents",
                "WCDOC",
                "file-text",
                "Documents read from Windchill. Windchill is the master; change them there.",
            ),
            ObjectKind::ChangeNotice => (
                "Windchill Change Notices",
                "windchill-change-notices",
                "WCCN",
                "file-diff",
                "Change notices read from Windchill. Windchill runs change control.",
            ),
        }
    }

    /// Columns of this kind's Windchill table: (key, name).
    pub fn columns(self) -> Vec<(&'static str, &'static str)> {
        let mut cols = vec![
            ("name", "Name"),
            ("wc_revision", "Revision"),
            ("state", "State"),
            ("wc_created_by", "Created by"),
            ("wc_modified_by", "Modified by"),
            ("wc_modified", "Last modified"),
        ];
        if self != ObjectKind::ChangeNotice {
            cols.push(("change_notice", "Latest change notice"));
        }
        cols
    }
}

/// Columns whose change in Windchill makes links to the object suspect.
pub const SUSPECT_COLUMNS: [&str; 2] = ["wc_revision", "state"];

/// The Windchill connection, or none when Windchill is off. Added to every
/// request by the router.
#[derive(Clone, Default)]
pub struct WindchillState(pub Option<Arc<WindchillClient>>);

impl WindchillState {
    pub fn client(&self) -> AppResult<&Arc<WindchillClient>> {
        self.0.as_ref().ok_or_else(|| {
            AppError::Conflict(
                "Windchill isn't connected. An administrator sets WINDCHILL_URL (see docs/windchill-setup.md)."
                    .into(),
            )
        })
    }
}

impl From<WcError> for AppError {
    fn from(e: WcError) -> Self {
        AppError::Upstream(e.to_string())
    }
}

/// The Windchill object kind of a table, if it is a Windchill table.
pub fn table_kind(item_type: &ItemType) -> Option<ObjectKind> {
    if !item_type.is_external {
        return None;
    }
    item_type
        .external_source
        .as_deref()
        .and_then(ObjectKind::from_source)
}

fn read_only(name: &str) -> AppError {
    AppError::Locked(format!(
        "{name} come from Windchill and are read-only here. Change them in Windchill; the next sync brings the change in."
    ))
}

/// Refuses writes to a Windchill table's records or columns.
pub fn ensure_writable(item_type: &ItemType) -> AppResult<()> {
    match table_kind(item_type) {
        Some(_) => Err(read_only(&item_type.name)),
        None => Ok(()),
    }
}

/// [`ensure_writable`] for a table known by id (handlers that start from a record).
pub async fn ensure_writable_id(conn: &mut PgConnection, item_type_id: Uuid) -> AppResult<()> {
    let row: Option<(String, bool, Option<String>)> =
        sqlx::query_as("SELECT name, is_external, external_source FROM item_types WHERE id = $1")
            .bind(item_type_id)
            .fetch_optional(conn)
            .await?;
    match row {
        Some((name, true, Some(source))) if ObjectKind::from_source(&source).is_some() => {
            Err(read_only(&name))
        }
        _ => Ok(()),
    }
}

/// The Windchill table for a kind, if it has been created.
pub async fn table_for_kind(pool: &PgPool, kind: ObjectKind) -> AppResult<Option<ItemType>> {
    Ok(sqlx::query_as::<_, ItemType>(&format!(
        "SELECT {} FROM item_types WHERE is_external AND external_source = $1",
        ITEM_TYPE_COLUMNS
    ))
    .bind(kind.source())
    .fetch_optional(pool)
    .await?)
}

/// Creates the three Windchill tables and their columns if they don't exist.
/// Safe to call on every start and from several processes at once.
pub async fn ensure_tables(pool: &PgPool) -> AppResult<()> {
    let mut tx = pool.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(3)")
        .execute(&mut *tx)
        .await?;
    for kind in ObjectKind::ALL {
        let (name, slug, prefix, icon, description) = kind.table();
        let existing: Option<Uuid> = sqlx::query_scalar(
            "SELECT id FROM item_types WHERE is_external AND external_source = $1",
        )
        .bind(kind.source())
        .fetch_optional(&mut *tx)
        .await?;
        let type_id = match existing {
            Some(id) => id,
            None => {
                let clash: Option<String> = sqlx::query_scalar(
                    "SELECT name FROM item_types WHERE name = $1 OR slug = $2 OR code_prefix = $3",
                )
                .bind(name)
                .bind(slug)
                .bind(prefix)
                .fetch_optional(&mut *tx)
                .await?;
                if let Some(other) = clash {
                    tracing::warn!(
                        "Not creating the {name} table: the table '{other}' already uses its name, URL or prefix"
                    );
                    continue;
                }
                let id = Uuid::now_v7();
                sqlx::query(
                    r#"INSERT INTO item_types (id, name, slug, code_prefix, description, icon,
                                               label_field_key, is_external, external_source, id_mode)
                       VALUES ($1, $2, $3, $4, $5, $6, 'name', true, $7, 'user')"#,
                )
                .bind(id)
                .bind(name)
                .bind(slug)
                .bind(prefix)
                .bind(description)
                .bind(icon)
                .bind(kind.source())
                .execute(&mut *tx)
                .await?;
                crate::audit::insert_outbox(
                    &mut tx,
                    "item_type",
                    id,
                    "ITEM_TYPE_CREATED",
                    serde_json::json!({ "name": name, "slug": slug, "external_source": kind.source() }),
                )
                .await?;
                id
            }
        };
        for (order, (key, col_name)) in kind.columns().into_iter().enumerate() {
            sqlx::query(
                r#"INSERT INTO field_definitions (id, item_type_id, name, key, data_type, config, is_required, display_order)
                   VALUES ($1, $2, $3, $4, 'text', '{}', false, $5)
                   ON CONFLICT (item_type_id, key) DO NOTHING"#,
            )
            .bind(Uuid::now_v7())
            .bind(type_id)
            .bind(col_name)
            .bind(key)
            .bind(order as i32)
            .execute(&mut *tx)
            .await?;
        }
    }
    tx.commit().await?;
    Ok(())
}
