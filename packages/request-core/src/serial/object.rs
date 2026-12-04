//! Redundancy over one canonical addressed value, not authentication or freshness.

use serde_json::Value;
use sha2::{Digest as _, Sha256};

use super::{Key, NestedSchemas, Table, validate_value};
use crate::Error;

const VERSION: [u8; 4] = 1_u32.to_be_bytes();
const DOMAIN: &[u8] = b"superloop-request-store-object-v1\0";

fn framed(hash: &mut Sha256, bytes: &[u8]) {
    hash.update((bytes.len() as u64).to_be_bytes());
    hash.update(bytes);
}

fn checksum(identity: &str, table: Table, key: &[u8], value: &[u8]) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(DOMAIN);
    hash.update(VERSION);
    let identity = serde_json::to_vec(identity).expect("string serialization cannot fail");
    framed(&mut hash, &identity);
    framed(&mut hash, table.name().as_bytes());
    framed(&mut hash, key);
    framed(&mut hash, value);
    hash.finalize().into()
}

/// A diagnostic locator, never an identity or authority to repair a row.
#[must_use]
pub fn key_handle(key: &[u8]) -> String {
    let digest = Sha256::digest(key);
    format!(
        "{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        digest[0], digest[1], digest[2], digest[3], digest[4], digest[5], digest[6], digest[7]
    )
}

fn integrity(table: Table, key: &[u8], category: &'static str) -> Error {
    Error::new(
        "request-store-integrity",
        format!("{}: {}: {}", table.name(), category, key_handle(key)),
    )
}

fn within_input_bound(len: usize) -> bool {
    u64::try_from(len).is_ok_and(|length| length <= crate::OWNER_INPUT_CAP)
}

/// Serialize only a validated schema value into a checksummed envelope.
///
/// # Errors
/// Refuses invalid identity, key or value and a failed serializer.
pub fn envelope(
    identity: &str,
    key: &Key,
    value: &Value,
    domains: &dyn NestedSchemas,
) -> Result<Vec<u8>, Error> {
    if !crate::hex(identity, 32) {
        return Err(Error::new("request-store-schema", "store identity"));
    }
    let bytes = key.encode();
    validate_value(key, value, domains)?;
    let canonical = serde_json::to_vec(value)
        .map_err(|error| Error::new("request-store-schema", error.to_string()))?;
    if !within_input_bound(bytes.len()) || !within_input_bound(canonical.len()) {
        return Err(Error::new("request-store-schema", "object input bound"));
    }
    let mut result = Vec::with_capacity(36 + canonical.len());
    result.extend_from_slice(&VERSION);
    result.extend_from_slice(&checksum(identity, key.table, &bytes, &canonical));
    result.extend_from_slice(&canonical);
    Ok(result)
}

/// Check the exact stored bytes before decoding any application value.
///
/// # Errors
/// Refuses malformed, mismatched, noncanonical or domain-invalid content with a typed
/// table/category/key-handle diagnostic. It never writes a corrected checksum.
pub fn checked(
    identity: &str,
    table: Table,
    key_bytes: &[u8],
    stored: &[u8],
    domains: &dyn NestedSchemas,
) -> Result<Value, Error> {
    if !crate::hex(identity, 32) {
        return Err(integrity(table, key_bytes, "store identity"));
    }
    if stored.len() < 36 {
        return Err(integrity(table, key_bytes, "envelope length"));
    }
    if stored[..4] != VERSION {
        return Err(integrity(table, key_bytes, "envelope version"));
    }
    let candidate = &stored[36..];
    if !within_input_bound(key_bytes.len()) || !within_input_bound(candidate.len()) {
        return Err(integrity(table, key_bytes, "object input bound"));
    }
    if stored[4..36] != checksum(identity, table, key_bytes, candidate) {
        return Err(integrity(table, key_bytes, "checksum"));
    }
    let key =
        Key::decode(table, key_bytes).map_err(|_| integrity(table, key_bytes, "key schema"))?;
    let value: Value =
        serde_json::from_slice(candidate).map_err(|_| integrity(table, key_bytes, "value JSON"))?;
    if !serde_json::to_vec(&value).is_ok_and(|bytes| bytes == candidate) {
        return Err(integrity(table, key_bytes, "canonical JSON"));
    }
    validate_value(&key, &value, domains)
        .map_err(|_| integrity(table, key_bytes, "value schema"))?;
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct NoDomains;
    impl NestedSchemas for NoDomains {
        fn kind(&self, name: &str) -> Option<bool> {
            (name == "permission-case").then_some(false)
        }
        fn valid(&self, _: super::super::DomainValue<'_>, _: &Value) -> bool {
            false
        }
        fn body(&self, _: &str, _: &Value) -> bool {
            false
        }
        fn answer(&self, _: &str, _: &Value, _: &Value) -> bool {
            false
        }
        fn door_class(&self, _: &str, _: &Value) -> Option<String> {
            None
        }
    }

    /// ´test:unit:independent-framing-literal´
    #[test]
    fn independent_framing_literal() {
        let key = [0x61, 0x00, 0xff, 0x62, 0x00, 0x00];
        let mut input = Vec::new();
        input.extend_from_slice(b"superloop-request-store-object-v1\0");
        input.extend_from_slice(&1_u32.to_be_bytes());
        for field in [
            br#""fixture-store""#.as_slice(),
            b"pending".as_slice(),
            key.as_slice(),
            b"null".as_slice(),
        ] {
            input.extend_from_slice(&(field.len() as u64).to_be_bytes());
            input.extend_from_slice(field);
        }
        assert_eq!(input.len(), 102);
        assert_eq!(
            hex_bytes(&input),
            "73757065726c6f6f702d726571756573742d73746f72652d6f626a6563742d76310000000001000000000000000f22666978747572652d73746f726522000000000000000770656e64696e6700000000000000066100ff62000000000000000000046e756c6c"
        );
        assert_eq!(
            hex_bytes(&checksum("fixture-store", Table::Pending, &key, b"null")),
            "58aa11c4b4320c2c8e93a0e86c39517685f270410b69eb25b81c896ee351513a"
        );
    }

    /// ´test:unit:schema-valid-pending-literal´
    #[test]
    fn schema_valid_pending_literal() {
        use super::super::Field;
        let identity = "00000000000000000000000000000000";
        let request_id = "0000000000000000000000000000000000000000000000000000000000000000";
        let key = Key::new(
            Table::Pending,
            vec![
                Field::String("permission-case".into()),
                Field::String("filed".into()),
                Field::Unsigned(1),
                Field::String(request_id.into()),
            ],
        )
        .expect("fixed schema key");
        let key_bytes = key.encode();
        assert_eq!(
            hex_bytes(&key_bytes),
            "017065726d697373696f6e2d63617365000066696c656400000000000000000001303030303030303030303030303030303030303030303030303030303030303030303030303030303030303030303030303030303030303030303030303030300000"
        );
        assert_eq!(key_handle(&key_bytes), "708bc9936e3390b8");
        let envelope =
            envelope(identity, &key, &Value::Null, &NoDomains).expect("fixed schema row");
        assert_eq!(envelope.len(), 40);
        assert_eq!(
            hex_bytes(&envelope[4..36]),
            "1e522fdbae51c80c78f5610c7d08a20dd98a1792caa76b1b8270097728cd49b1"
        );
        assert_eq!(
            checked(identity, Table::Pending, &key_bytes, &envelope, &NoDomains),
            Ok(Value::Null)
        );
        let mut altered = envelope;
        altered[39] = b'0';
        let failure = checked(identity, Table::Pending, &key_bytes, &altered, &NoDomains)
            .expect_err("changed value with stale checksum");
        assert_eq!(failure.class, "request-store-integrity");
        assert!(failure.detail.contains("checksum"));
    }

    /// ´test:unit:schema-valid-value-change-needs-a-new-checksum´
    #[test]
    fn schema_valid_value_change_needs_a_new_checksum() {
        use super::super::Field;
        let identity = "00000000000000000000000000000000";
        let key = Key::new(Table::Metadata, vec![Field::String("generation".into())])
            .expect("generation key");
        let encoded = key.encode();
        let mut stored =
            envelope(identity, &key, &Value::from(1), &NoDomains).expect("valid generation");
        *stored.last_mut().expect("generation byte") = b'2';
        let failure = checked(identity, Table::Metadata, &encoded, &stored, &NoDomains)
            .expect_err("stale checksum over valid generation");
        assert_eq!(failure.class, "request-store-integrity");
        assert!(failure.detail.contains("checksum"));
        let renewed = envelope(identity, &key, &Value::from(2), &NoDomains)
            .expect("valid changed generation");
        assert_eq!(
            checked(identity, Table::Metadata, &encoded, &renewed, &NoDomains),
            Ok(Value::from(2))
        );
    }

    /// ´test:unit:stored-object-input-bound-precedes-parsing´
    #[test]
    fn stored_object_input_bound_precedes_parsing() {
        let limit =
            usize::try_from(crate::OWNER_INPUT_CAP).expect("test target can hold the input cap");
        assert!(within_input_bound(limit));
        assert!(!within_input_bound(limit + 1));
        assert!(!within_input_bound(usize::MAX));

        let key = Key::new(
            Table::Metadata,
            vec![super::super::Field::String("generation".into())],
        )
        .expect("generation key");
        let identity = "00000000000000000000000000000000";
        let mut oversized = vec![b'0'; limit + 37];
        oversized[..4].copy_from_slice(&VERSION);
        let error = checked(
            identity,
            Table::Metadata,
            &key.encode(),
            &oversized,
            &NoDomains,
        )
        .expect_err("oversized stored value before hashing or JSON parsing");
        assert!(error.detail.contains("object input bound"));
        drop(oversized);
        let mut stored =
            envelope(identity, &key, &Value::from(1), &NoDomains).expect("generation row");
        stored.truncate(35);
        let error = checked(
            identity,
            Table::Metadata,
            &key.encode(),
            &stored,
            &NoDomains,
        )
        .expect_err("short envelope");
        assert!(error.detail.contains("envelope length"));
    }

    fn hex_bytes(bytes: &[u8]) -> String {
        use std::fmt::Write as _;
        let mut text = String::new();
        for byte in bytes {
            let _written = write!(text, "{byte:02x}");
        }
        text
    }
}
