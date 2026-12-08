//! Logical entry charges use normalized counter fields, not their current digits.

use serde_json::Value;

use super::Key;
use crate::Error;

fn zero_logical_bytes(value: &mut Value) {
    match value {
        Value::Array(values) => {
            for value in values {
                zero_logical_bytes(value);
            }
        }
        Value::Object(fields) => {
            for (name, value) in fields {
                if name == "logical_bytes" {
                    *value = Value::from(0);
                } else {
                    zero_logical_bytes(value);
                }
            }
        }
        _ => {}
    }
}

/// Count one checked row's encoded key and normalized enveloped value.
///
/// The caller validates the row before using its charge in maintained totals.
///
/// # Errors
/// Refuses a serialization or length overflow.
pub(super) fn entry_charge(key: &Key, value: &Value) -> Result<u64, Error> {
    let mut normalized = value.clone();
    zero_logical_bytes(&mut normalized);
    let value_len = serde_json::to_vec(&normalized)
        .map_err(|error| Error::new("request-store-schema", error.to_string()))?
        .len();
    let length = key
        .encode()
        .len()
        .checked_add(36)
        .and_then(|length| length.checked_add(value_len))
        .ok_or_else(|| Error::new("request-store-schema", "entry charge overflow"))?;
    u64::try_from(length).map_err(|_| Error::new("request-store-schema", "entry charge overflow"))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::serial::{Field, Table};

    /// ´test:unit:logical-charge-zeros-nested-totals´
    #[test]
    fn logical_charge_zeros_nested_totals() {
        let key = Key::new(
            Table::History,
            vec![Field::String("0".repeat(64)), Field::Unsigned(0)],
        )
        .expect("history key");
        let short = json!({"logical_bytes":4,"current":{"logical_bytes":9}});
        let long = json!({"logical_bytes":123_456,"current":{"logical_bytes":9_999_999}});
        assert_eq!(entry_charge(&key, &short), entry_charge(&key, &long));
        // 75 key bytes + 36 envelope bytes + 49 normalized canonical JSON bytes.
        assert_eq!(entry_charge(&key, &short), Ok(160));
    }

    /// ´test:unit:gateway-member-charge-matches-encoded-entry´
    #[test]
    fn gateway_member_charge_matches_encoded_entry() {
        let key = Key::new(
            Table::GatewayMembers,
            vec![
                Field::String("loop".into()),
                Field::String("a".repeat(64)),
                Field::String("filed".into()),
                Field::Unsigned(7),
                Field::String("b".repeat(64)),
            ],
        )
        .expect("gateway key");
        let key_bytes = 1 + 6 + 66 + 7 + 8 + 66;
        assert_eq!(key.encode().len(), key_bytes);
        assert_eq!(
            entry_charge(&key, &Value::Null),
            Ok((key_bytes + 36 + 4) as u64)
        );
    }
}
