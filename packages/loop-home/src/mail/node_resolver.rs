//! Bind one complete registration to the local account database.

use super::node_registration::{NodeRegistration, Policy, RegisteredAccount, RegistrationError};
use std::collections::BTreeMap;

const SERVICE_NAME: &str = "superloop-node-mail";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Identity {
    pub uid: u32,
    pub gid: u32,
}

/// Database lookup. An absent name and a failed lookup remain distinct.
pub trait AccountDatabase {
    /// # Errors
    /// Reports a database failure; absence is a separate successful result.
    fn identity(&self, name: &str) -> Result<Option<Identity>, String>;
}

pub struct LocalAccountDatabase;

impl AccountDatabase for LocalAccountDatabase {
    fn identity(&self, name: &str) -> Result<Option<Identity>, String> {
        nix::unistd::User::from_name(name)
            .map(|user| {
                user.map(|u| Identity {
                    uid: u.uid.as_raw(),
                    gid: u.gid.as_raw(),
                })
            })
            .map_err(|error| error.to_string())
    }
}

/// A validated snapshot together with database identities. The manager identity
/// must come from the service manager, not a second database lookup.
#[derive(Debug)]
pub struct NodeResolver {
    registration: NodeRegistration,
    service: Identity,
    identities: BTreeMap<String, Identity>,
}

impl NodeResolver {
    /// Check every account and the service against the database and manager probe.
    ///
    /// # Errors
    /// Refuses missing, mismatched or unqueryable identities with their source named.
    pub fn new(
        registration: NodeRegistration,
        database: &impl AccountDatabase,
        manager_service: Identity,
    ) -> Result<Self, RegistrationError> {
        let service = lookup(
            database,
            SERVICE_NAME,
            &format!(
                "registration {} service {SERVICE_NAME:?}",
                registration.file
            ),
        )?;
        if service != manager_service {
            return Err(RegistrationError(format!(
                "registration {} service {SERVICE_NAME}: user database uid:gid {}:{} differs from service manager uid:gid {}:{}; correct the service identity before applying registration",
                registration.file,
                service.uid,
                service.gid,
                manager_service.uid,
                manager_service.gid
            )));
        }
        let mut identities = BTreeMap::new();
        for row in registration.accounts() {
            let place = format!(
                "registration {} accounts[{}].name {:?}",
                registration.file, row.index, row.name
            );
            if row.name == SERVICE_NAME {
                return Err(RegistrationError(format!(
                    "{place}: the service cannot be a recipient; remove this row"
                )));
            }
            let identity = lookup(database, &row.name, &place)?;
            if identity.uid != row.uid {
                return Err(RegistrationError(format!(
                    "registration {} accounts[{}].uid: database resolves {:?} to {}, not {}; correct the uid before applying registration",
                    registration.file, row.index, row.name, identity.uid, row.uid
                )));
            }
            if identity.uid == service.uid {
                return Err(RegistrationError(format!(
                    "registration {} accounts[{}].uid: service uid {} cannot be a recipient; remove this row",
                    registration.file, row.index, service.uid
                )));
            }
            identities.insert(row.name.clone(), identity);
        }
        Ok(Self {
            registration,
            service,
            identities,
        })
    }

    #[must_use]
    pub fn account(&self, name: &str) -> Option<&RegisteredAccount> {
        self.registration.accounts.get(name)
    }

    #[must_use]
    pub fn identity(&self, name: &str) -> Option<Identity> {
        self.identities.get(name).copied()
    }

    pub fn accounts(&self) -> impl Iterator<Item = &RegisteredAccount> {
        self.registration.accounts()
    }

    #[must_use]
    pub fn permits(&self, sender: &str, recipient: &str) -> bool {
        self.registration.accounts.contains_key(sender)
            && self.registration.accounts.contains_key(recipient)
            && (self.registration.policy == Policy::Open
                || self
                    .registration
                    .pairs
                    .contains(&(sender.to_owned(), recipient.to_owned())))
    }

    #[must_use]
    pub const fn service(&self) -> Identity {
        self.service
    }
}

fn lookup(
    database: &impl AccountDatabase,
    name: &str,
    place: &str,
) -> Result<Identity, RegistrationError> {
    match database.identity(name) {
        Ok(Some(identity)) => Ok(identity),
        Ok(None) => Err(RegistrationError(format!(
            "{place}: absent from local user database; correct registration or create the account"
        ))),
        Err(reason) => Err(RegistrationError(format!(
            "{place}: local user database lookup failed: {reason}; retry after repairing lookup"
        ))),
    }
}
