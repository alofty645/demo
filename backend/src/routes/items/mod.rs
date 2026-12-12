//! Item (record) handlers, split by concern so workstreams can own separate files.

mod approval;
mod audit;
pub(crate) mod crud;
pub(crate) mod hydrate;
mod lifecycle;
mod links;
pub(crate) mod revisions;

pub use approval::get_item_approval;
pub use audit::get_item_audit;
pub use crud::{bulk_update_items, create_item, get_item, list_items, update_item};
pub(crate) use lifecycle::next_revision;
pub use lifecycle::{
    approve_item, clear_suspect, list_approvals, reject_item, release_item, revise_item,
    submit_item,
};
pub use links::get_item_graph;
pub use revisions::{compare_revisions, get_item_revisions};
