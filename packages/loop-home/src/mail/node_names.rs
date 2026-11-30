//! Literal account names for node-local mail; membership belongs to the resolver.

use super::instant::Instant;
use super::names::{AddressDomain, NameError, NodeNameReason, Submission};

/// Lexical node mail domain, independent of a registration or user database.
#[derive(Debug)]
pub struct NodeAddressDomain;

impl AddressDomain for NodeAddressDomain {
    fn address(&self, value: &str) -> Result<(), NameError> {
        if value.is_empty()
            || value == "."
            || value == ".."
            || value.contains('/')
            || value.contains('\0')
        {
            return Err(NameError::Node(NodeNameReason::AddressComponent));
        }
        if value.starts_with("sending-") || value.starts_with("receiving-") {
            return Err(NameError::Node(NodeNameReason::AddressComponent));
        }
        if value.len() > 255 {
            return Err(NameError::Node(NodeNameReason::Length {
                actual: value.len(),
                maximum: 255,
            }));
        }
        Ok(())
    }

    fn submission(&self, filename: &str) -> Result<Submission, NameError> {
        let stem = filename
            .strip_suffix(".letter")
            .ok_or(NameError::Node(NodeNameReason::Suffix))?;
        let (recipient, slug) = stem
            .rsplit_once('.')
            .ok_or(NameError::Node(NodeNameReason::SlugMissing))?;
        self.address(recipient)?;
        if !(1..=64).contains(&slug.len())
            || !slug
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        {
            return Err(NameError::Node(NodeNameReason::SlugSpelling));
        }
        if filename.len() > 255 {
            return Err(NameError::Node(NodeNameReason::Length {
                actual: filename.len(),
                maximum: 255,
            }));
        }
        Ok(Submission {
            recipient: recipient.to_owned(),
            slug: slug.to_owned(),
        })
    }

    fn delivery_name(&self, address: &str, instant: &Instant) -> Result<String, NameError> {
        self.address(address)?;
        let name = format!("{address}.{instant}.letter");
        if name.len() > 255 {
            return Err(NameError::Node(NodeNameReason::Length {
                actual: name.len(),
                maximum: 255,
            }));
        }
        Ok(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mail::HostAddressDomain;

    /// ´claim:loophome:node-names-preserve-literal-accounts´
    /// ´test:unit:node-names-preserve-literal-accounts´
    #[test]
    fn node_names_preserve_literal_accounts() {
        let node = NodeAddressDomain;
        for recipient in [
            "build-team",
            "build.team",
            "build_team",
            "build%2Eteam",
            "équipe",
        ] {
            let name = format!("{recipient}.question-1.letter");
            assert_eq!(
                node.submission(&name).expect("literal submission"),
                Submission {
                    recipient: recipient.to_owned(),
                    slug: "question-1".to_owned(),
                }
            );
            let instant = Instant::parse("2026-11-29T18:00:00.123Z").expect("instant");
            assert_eq!(
                node.delivery_name(recipient, &instant)
                    .expect("delivery name"),
                format!("{recipient}.{instant}.letter")
            );
        }
        assert!(HostAddressDomain.address("build_team").is_err());
        assert!(
            HostAddressDomain
                .submission("build.team.q1.letter")
                .is_err()
        );
        assert_eq!(
            NameError::Host.to_string(),
            "invalid-name: expected the mail identity production"
        );
        for address in ["", ".", "..", "a/b", "a\0b"] {
            assert_eq!(
                node.address(address),
                Err(NameError::Node(NodeNameReason::AddressComponent))
            );
        }
        assert_eq!(
            node.submission("build-team.q1.txt"),
            Err(NameError::Node(NodeNameReason::Suffix))
        );
        assert_eq!(
            node.submission("build-team.letter"),
            Err(NameError::Node(NodeNameReason::SlugMissing))
        );
        for bad in [
            "build-team..letter",
            "build-team.Q1.letter",
            "build-team.q_1.letter",
        ] {
            assert_eq!(
                node.submission(bad),
                Err(NameError::Node(NodeNameReason::SlugSpelling))
            );
        }
        assert_eq!(
            node.address(&"a".repeat(256)),
            Err(NameError::Node(NodeNameReason::Length {
                actual: 256,
                maximum: 255,
            }))
        );
        let long = format!("{}.{}.letter", "a".repeat(223), "b".repeat(26));
        assert_eq!(
            node.submission(&long),
            Err(NameError::Node(NodeNameReason::Length {
                actual: 257,
                maximum: 255,
            }))
        );
        assert_eq!(
            node.submission(&format!("{}.{}.letter", "a".repeat(223), "b".repeat(24)))
                .expect("complete basename at limit")
                .recipient,
            "a".repeat(223)
        );
        assert!(Instant::parse("2026-02-30T18:00:00.123Z").is_err());
        assert!(node.address("sending-work").is_err());
    }
}
