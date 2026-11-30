//! Mail identity and transport contracts.
//!
//! Names follow the generic specification's ``reg:mail:identity-names`` and
//! ``req:mail:name-alignment`` without command-word or lexical length exclusions.

pub mod instant;
pub mod journal;
mod names;
mod node_lease;
pub mod node_names;
pub mod node_observation;
pub mod node_provision;
mod node_reason;
pub mod node_registration;
pub mod node_resolver;
pub mod node_sending;
mod preparation_index;
pub mod publication;
mod store;

pub use names::{
    Address, AddressDomain, HostAddressDomain, NameError, Outgoing, Submission, valid_identity_name,
};

pub mod acl;
mod activity;
pub mod command;
pub mod configuration;
mod directory;
mod entry_anchors;
mod io;
mod notify;
mod refusal;
mod retry;
mod service;

pub mod configuration_store;
pub mod provision;

pub mod birth;

pub mod worker_provision;

pub mod reply_entry;
pub mod steering;

pub mod migration;

mod migration_metadata;

pub mod migration_tree;

pub mod migration_relocation;

pub mod migration_hold;

pub mod migration_history;

pub mod migration_inventory;

pub mod migration_control;

pub mod migration_cutover;

mod worker_anchors;
