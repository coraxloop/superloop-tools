//! A complete candidate for the administrator's node mail registration.
//! Parsing and resolution have no filesystem side effects.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::Deserialize;

use super::names::AddressDomain;
use super::node_names::NodeAddressDomain;

#[derive(Debug, Clone, Eq, PartialEq)]
pub struct RegistrationError(pub(crate) String);

impl fmt::Display for RegistrationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for RegistrationError {}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Policy {
    Open,
    Listed,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRegistration {
    recipients: Policy,
    accounts: Vec<RawAccount>,
    pairs: Option<Vec<[String; 2]>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawAccount {
    name: String,
    uid: u32,
}

/// One exact name and its expected local numeric identity.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RegisteredAccount {
    pub name: String,
    pub uid: u32,
    pub(super) index: usize,
}

/// Whole validated candidate. A service later installs it atomically with admission.
#[derive(Clone, Debug)]
pub struct NodeRegistration {
    pub(super) file: String,
    pub(super) accounts: BTreeMap<String, RegisteredAccount>,
    pub(super) policy: Policy,
    pub(super) pairs: BTreeSet<(String, String)>,
}

fn error(file: &str, context: impl AsRef<str>) -> RegistrationError {
    RegistrationError(format!("registration {file}: {}", context.as_ref()))
}

fn complete_name(
    file: &str,
    index: usize,
    account: &str,
    name: &str,
) -> Result<(), RegistrationError> {
    if name.len() > 255 {
        return Err(error(
            file,
            format!(
                "accounts[{index}].name {account:?}: complete name {name:?} is {} bytes; one filename component permits 255. Choose a shorter account name.",
                name.len()
            ),
        ));
    }
    Ok(())
}

fn checked_pairs(
    file: &str,
    policy: &Policy,
    rows: Option<Vec<[String; 2]>>,
    accounts: &BTreeMap<String, RegisteredAccount>,
) -> Result<BTreeSet<(String, String)>, RegistrationError> {
    let mut pairs = BTreeSet::new();
    match (policy, rows) {
        (Policy::Open, None) => {}
        (Policy::Open, Some(_)) => {
            return Err(error(
                file,
                "pairs: remove pairs when recipients = \"open\"",
            ));
        }
        (Policy::Listed, None) => {
            return Err(error(
                file,
                "pairs: add pairs = [] or directed pairs when recipients = \"listed\"",
            ));
        }
        (Policy::Listed, Some(rows)) => {
            for (index, [sender, recipient]) in rows.into_iter().enumerate() {
                if !accounts.contains_key(&sender) || !accounts.contains_key(&recipient) {
                    return Err(error(
                        file,
                        format!(
                            "pairs[{index}] [{sender:?}, {recipient:?}]: both names must occur in accounts. Add the account or correct the pair."
                        ),
                    ));
                }
                if !pairs.insert((sender.clone(), recipient.clone())) {
                    return Err(error(
                        file,
                        format!(
                            "pairs[{index}] [{sender:?}, {recipient:?}]: duplicate directed pair. Keep one."
                        ),
                    ));
                }
            }
        }
    }
    Ok(pairs)
}

impl NodeRegistration {
    /// Parse an entire candidate without changing registration or mailbox state.
    ///
    /// # Errors
    /// Names the file, key or account and the reason for invalid input.
    pub fn parse(file: &str, bytes: &[u8]) -> Result<Self, RegistrationError> {
        let source = std::str::from_utf8(bytes).map_err(|e| {
            error(
                file,
                format!(
                    "encoding at byte {}: expected UTF-8. Save the file as UTF-8 before applying it.",
                    e.valid_up_to()
                ),
            )
        })?;
        let value: toml::Value =
            toml::from_str(source).map_err(|e: toml::de::Error| toml_error(file, source, &e))?;
        if value.get("recipients").is_none() {
            return Err(error(
                file,
                "Missing recipients setting. Add recipients = \"open\", or select \"listed\" and supply pairs.",
            ));
        }
        let raw: RawRegistration =
            toml::from_str(source).map_err(|e: toml::de::Error| toml_error(file, source, &e))?;
        let domain = NodeAddressDomain;
        let mut accounts = BTreeMap::new();
        let mut uids = BTreeSet::new();
        for (index, row) in raw.accounts.into_iter().enumerate() {
            domain.address(&row.name).map_err(|e| {
                error(
                    file,
                    format!(
                        "accounts[{index}].name {:?}: {e}. Correct the name before applying this file.",
                        row.name
                    ),
                )
            })?;
            // All permitted slugs and both working and final spellings must fit.
            for name in [
                format!("{}.{}.letter", row.name, "a".repeat(64)),
                format!("sending-{}.{}.letter", row.name, "a".repeat(64)),
                format!("receiving-{}.{}.letter", row.name, "a".repeat(64)),
                format!("{}.2026-12-31T23:59:59.999Z.letter", row.name),
            ] {
                complete_name(file, index, &row.name, &name)?;
            }
            if accounts
                .insert(
                    row.name.clone(),
                    RegisteredAccount {
                        name: row.name.clone(),
                        uid: row.uid,
                        index,
                    },
                )
                .is_some()
            {
                return Err(error(
                    file,
                    format!(
                        "accounts[{index}].name {:?}: duplicate account. Keep one row for each account.",
                        row.name
                    ),
                ));
            }
            if !uids.insert(row.uid) {
                return Err(error(
                    file,
                    format!(
                        "accounts[{index}].uid {}: duplicate uid. Give each account its own uid.",
                        row.uid
                    ),
                ));
            }
        }
        let pairs = checked_pairs(file, &raw.recipients, raw.pairs, &accounts)?;
        Ok(Self {
            file: file.to_owned(),
            accounts,
            policy: raw.recipients,
            pairs,
        })
    }

    pub fn accounts(&self) -> impl Iterator<Item = &RegisteredAccount> {
        self.accounts.values()
    }
}

fn toml_error(file: &str, source: &str, e: &toml::de::Error) -> RegistrationError {
    let location = e.span().map_or_else(String::new, |span| {
        let before = &source[..span.start];
        let line = before.bytes().filter(|b| *b == b'\n').count() + 1;
        let column = before
            .rsplit('\n')
            .next()
            .map_or(1, |s| s.chars().count() + 1);
        format!("line {line} column {column}: ")
    });
    error(
        file,
        format!(
            "{location}TOML: {}. Correct it before applying this file.",
            e.message().trim_end()
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mail::node_resolver::{AccountDatabase, Identity, NodeResolver};

    struct Database(BTreeMap<String, Result<Option<Identity>, String>>);

    impl AccountDatabase for Database {
        fn identity(&self, name: &str) -> Result<Option<Identity>, String> {
            self.0.get(name).cloned().unwrap_or(Ok(None))
        }
    }

    /// ´claim:loophome:node-registration-validates-complete-policy´
    /// ´test:unit:node-registration-validates-complete-policy´
    #[test]
    fn node_registration_validates_complete_policy() {
        let parse =
            |s: &str| NodeRegistration::parse("/etc/superloop-node-mail.toml", s.as_bytes());
        assert!(
            parse("accounts = []")
                .unwrap_err()
                .to_string()
                .contains("Missing recipients")
        );
        assert!(
            parse("recipients = 'open'\naccounts = []\nextra = 1")
                .unwrap_err()
                .to_string()
                .contains("extra")
        );
        assert!(
            parse("recipients = 'open'\naccounts = [{name='a',uid=1},{name='b',uid=1}]")
                .unwrap_err()
                .to_string()
                .contains("duplicate uid")
        );
        let listed = parse("recipients = 'listed'\naccounts = [{name='a',uid=1},{name='b',uid=2}]\npairs = [['a','b']]").unwrap();
        assert!(listed.pairs.contains(&("a".to_owned(), "b".to_owned())));
        assert!(!listed.pairs.contains(&("b".to_owned(), "a".to_owned())));
        assert!(
            parse("recipients = 'listed'\naccounts = []")
                .unwrap_err()
                .to_string()
                .contains("pairs")
        );
        assert!(
            parse("recipients = 'open'\naccounts = [{name='sending-a',uid=1}]")
                .unwrap_err()
                .to_string()
                .contains("sending-a")
        );
        let long = format!(
            "recipients = 'open'\naccounts = [{{name='{}',uid=1}}]",
            "a".repeat(174)
        );
        assert!(parse(&long).unwrap_err().to_string().contains("receiving-"));
        let at_limit = format!(
            "recipients = 'open'\naccounts = [{{name='{}',uid=1}}]",
            "a".repeat(173)
        );
        assert!(parse(&at_limit).is_ok());
        for (candidate, expected) in [
            (
                "recipients = 'open'\naccounts = [{name='a',uid=1},{name='a',uid=2}]",
                "duplicate account",
            ),
            (
                "recipients = 'listed'\naccounts = [{name='a',uid=1}]\npairs = [['a','b']]",
                "pairs[0]",
            ),
            (
                "recipients = 'listed'\naccounts = [{name='a',uid=1}]\npairs = [['a','a'],['a','a']]",
                "duplicate directed pair",
            ),
            (
                "recipients = 'open'\naccounts = [{name='a',uid=1}]\npairs = [['a','a']]",
                "remove pairs",
            ),
        ] {
            assert!(parse(candidate).unwrap_err().to_string().contains(expected));
        }

        resolver_cases();
    }

    fn resolver_cases() {
        let parse =
            |s: &str| NodeRegistration::parse("/etc/superloop-node-mail.toml", s.as_bytes());
        let candidate =
            || parse("recipients = 'open'\naccounts = [{name='build.team',uid=24001}]").unwrap();
        let service = Identity { uid: 2, gid: 2 };
        let mut database = Database(BTreeMap::from([(
            "superloop-node-mail".to_owned(),
            Ok(Some(service)),
        )]));
        assert!(
            NodeResolver::new(candidate(), &database, service)
                .unwrap_err()
                .to_string()
                .contains("absent")
        );
        assert!(
            NodeResolver::new(candidate(), &database, service)
                .unwrap_err()
                .to_string()
                .contains("registration /etc/superloop-node-mail.toml accounts[0].name")
        );
        database
            .0
            .insert("build.team".to_owned(), Err("unavailable".to_owned()));
        assert!(
            NodeResolver::new(candidate(), &database, service)
                .unwrap_err()
                .to_string()
                .contains("lookup failed")
        );
        database.0.insert(
            "build.team".to_owned(),
            Ok(Some(Identity {
                uid: 24002,
                gid: 24002,
            })),
        );
        assert!(
            NodeResolver::new(candidate(), &database, service)
                .unwrap_err()
                .to_string()
                .contains("not 24001")
        );
        database.0.insert(
            "build.team".to_owned(),
            Ok(Some(Identity {
                uid: 24001,
                gid: 24001,
            })),
        );
        assert!(NodeResolver::new(candidate(), &database, service).is_ok());
        let service_row =
            parse("recipients = 'open'\naccounts = [{name='superloop-node-mail',uid=2}]").unwrap();
        assert!(
            NodeResolver::new(service_row, &database, service)
                .unwrap_err()
                .to_string()
                .contains("accounts[0].name")
        );
        let service_uid =
            parse("recipients = 'open'\naccounts = [{name='build.team',uid=2}]").unwrap();
        database
            .0
            .insert("build.team".to_owned(), Ok(Some(service)));
        assert!(
            NodeResolver::new(service_uid, &database, service)
                .unwrap_err()
                .to_string()
                .contains("service uid")
        );
        assert!(
            NodeResolver::new(candidate(), &database, Identity { uid: 3, gid: 2 })
                .unwrap_err()
                .to_string()
                .contains("service manager")
        );
        assert!(
            NodeResolver::new(candidate(), &database, Identity { uid: 2, gid: 3 })
                .unwrap_err()
                .to_string()
                .contains("service manager")
        );
    }
}
