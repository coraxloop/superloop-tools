//! Addressed private storage. This module has no live caller until conversion.

mod accounting;
mod indexes;
mod initial;
mod key;
mod mutation;
mod object;
mod open;
mod read;
mod schema;

use accounting::entry_charge;
pub use initial::initial_rows;
pub use key::{Field, Key, KeyPrefix, Table};
pub use mutation::{ApprovalStep, ApprovalVisit, Mutation, PreparedTotals};
pub use object::{checked, envelope, key_handle};
pub use open::{Opened, ReadOpened, initialize_empty, open, open_read_only};
pub use read::{
    CheckedRequest, HistoryPage, IndexPage, IndexedRequest, OldestPending, ReadScope, RequestPage,
};
pub use schema::{
    DomainValue, KindSchemas, NestedSchemas, PermissionEscalation, PermissionFollowup,
    PermissionFollowupKind, validate_value,
};
