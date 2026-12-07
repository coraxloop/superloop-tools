//! The one versioned byte ordering for addressed table keys.

use crate::Error;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Table {
    Requests,
    IdentityAliases,
    History,
    ReviewIds,
    Pending,
    GatewayMembers,
    RunMembers,
    Runs,
    Approvals,
    Unresolved,
    ShapeMembers,
    Shapes,
    LearnedEvidence,
    Policy,
    Operations,
    Payloads,
    Metadata,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Field {
    String(String),
    Unsigned(u64),
    OptionalString(Option<String>),
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum FieldType {
    String,
    Unsigned,
    OptionalString,
}

use FieldType::{OptionalString as O, String as S, Unsigned as U};

impl Table {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Requests => "requests",
            Self::IdentityAliases => "identity_aliases",
            Self::History => "history",
            Self::ReviewIds => "review_ids",
            Self::Pending => "pending",
            Self::GatewayMembers => "gateway_members",
            Self::RunMembers => "run_members",
            Self::Runs => "runs",
            Self::Approvals => "approvals",
            Self::Unresolved => "unresolved",
            Self::ShapeMembers => "shape_members",
            Self::Shapes => "shapes",
            Self::LearnedEvidence => "learned_evidence",
            Self::Policy => "policy",
            Self::Operations => "operations",
            Self::Payloads => "payloads",
            Self::Metadata => "metadata",
        }
    }

    const fn fields(self) -> &'static [FieldType] {
        match self {
            Self::Requests | Self::Runs | Self::Unresolved | Self::Operations | Self::Metadata => {
                &[S]
            }
            Self::IdentityAliases | Self::ShapeMembers | Self::LearnedEvidence => match self {
                Self::IdentityAliases => &[S, S, S],
                Self::ShapeMembers => &[S, S, S, S],
                _ => &[S, S, S, S, S],
            },
            Self::History => &[S, U],
            Self::ReviewIds | Self::RunMembers | Self::Payloads => &[S, S],
            Self::Pending => &[S, S, U, S],
            Self::GatewayMembers => &[S, S, S, U, S],
            Self::Approvals => &[S, S, S, S, S, S, S, O, O, U, S],
            Self::Shapes | Self::Policy => &[S, S, S],
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Key {
    pub(super) table: Table,
    pub(super) fields: Vec<Field>,
}

/// A validated prefix of complete typed fields in one table's key order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct KeyPrefix {
    table: Table,
    fields: Vec<Field>,
}

impl KeyPrefix {
    /// Validate the provided leading fields against the table's key schema.
    ///
    /// # Errors
    /// Refuses too many fields, wrong types, or invalid names already present.
    pub fn new(table: Table, fields: Vec<Field>) -> Result<Self, Error> {
        if !valid_fields(table, &fields, false) {
            return Err(schema("key prefix fields"));
        }
        validate_names(table, &fields)?;
        Ok(Self { table, fields })
    }

    #[must_use]
    pub const fn table(&self) -> Table {
        self.table
    }

    pub(super) const fn field_count(&self) -> usize {
        self.fields.len()
    }

    /// Return the inclusive lower and exclusive upper bound for matching keys.
    #[must_use]
    pub fn bounds(&self) -> (Vec<u8>, Vec<u8>) {
        let lower = encode_fields(&self.fields);
        let mut upper = lower.clone();
        for index in (0..upper.len()).rev() {
            if upper[index] != u8::MAX {
                upper[index] += 1;
                upper.truncate(index + 1);
                break;
            }
        }
        (lower, upper)
    }
}

fn valid_fields(table: Table, fields: &[Field], complete: bool) -> bool {
    let expected = table.fields();
    (if complete {
        fields.len() == expected.len()
    } else {
        fields.len() <= expected.len()
    }) && fields.iter().zip(expected).all(|(field, ty)| {
        matches!(
            (field, ty),
            (Field::String(_), S) | (Field::Unsigned(_), U) | (Field::OptionalString(_), O)
        )
    })
}

impl Key {
    #[must_use]
    pub const fn table(&self) -> Table {
        self.table
    }

    /// Validate typed key fields before writing their ordered bytes.
    ///
    /// # Errors
    /// Refuses a wrong arity, wrong field type, or a table-specific invalid name.
    pub fn new(table: Table, fields: Vec<Field>) -> Result<Self, Error> {
        if !valid_fields(table, &fields, true) {
            return Err(schema("key fields"));
        }
        validate_names(table, &fields)?;
        let key = Self { table, fields };
        Ok(key)
    }

    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        encode_fields(&self.fields)
    }

    /// Parse one complete key, refusing invalid and noncanonical encodings.
    ///
    /// # Errors
    /// Refuses unknown versions, malformed fields, and trailing bytes.
    pub fn decode(table: Table, bytes: &[u8]) -> Result<Self, Error> {
        if bytes.first() != Some(&1) {
            return Err(schema("key version"));
        }
        let mut rest = &bytes[1..];
        let mut fields = Vec::with_capacity(table.fields().len());
        for ty in table.fields() {
            fields.push(match ty {
                S => Field::String(decode_string(&mut rest)?),
                U => {
                    let value = rest.get(..8).ok_or_else(|| schema("unsigned key field"))?;
                    rest = &rest[8..];
                    Field::Unsigned(u64::from_be_bytes(
                        value.try_into().map_err(|_| schema("unsigned key field"))?,
                    ))
                }
                O => {
                    let tag = *rest.first().ok_or_else(|| schema("optional key field"))?;
                    rest = &rest[1..];
                    match tag {
                        0 => Field::OptionalString(None),
                        1 => Field::OptionalString(Some(decode_string(&mut rest)?)),
                        _ => return Err(schema("optional key tag")),
                    }
                }
            });
        }
        if !rest.is_empty() {
            return Err(schema("trailing key bytes"));
        }
        let key = Self::new(table, fields)?;
        if key.encode() != bytes {
            return Err(schema("noncanonical key"));
        }
        Ok(key)
    }
}

fn validate_names(table: Table, fields: &[Field]) -> Result<(), Error> {
    let string = |index: usize| match fields.get(index) {
        Some(Field::String(value)) => Some(value.as_str()),
        _ => None,
    };
    let id_index = match table {
        Table::Requests
        | Table::Unresolved
        | Table::History
        | Table::ReviewIds
        | Table::Payloads => Some(0),
        Table::Pending | Table::ShapeMembers => Some(3),
        Table::GatewayMembers | Table::LearnedEvidence => Some(4),
        Table::RunMembers => Some(1),
        _ => None,
    };
    if id_index
        .and_then(string)
        .is_some_and(|id| !crate::hex(id, 64))
    {
        return Err(schema("request identity"));
    }
    if table == Table::Metadata
        && string(0).is_some_and(|name| {
            !matches!(
                name,
                "identity" | "generation" | "approval-order" | "policy-manifest"
            )
        })
    {
        return Err(schema("metadata name"));
    }
    if table == Table::IdentityAliases {
        if string(0).is_some_and(|kind| kind != "door") {
            return Err(schema("alias kind"));
        }
        if string(1).is_some_and(str::is_empty) {
            return Err(schema("alias run prefix"));
        }
        if let (Some(run), Some(legacy)) = (string(1), string(2))
            && !legacy.starts_with(&format!("{run}:"))
        {
            return Err(schema("alias run prefix"));
        }
    }
    if table == Table::ReviewIds && string(1).is_some_and(|id| !crate::hex(id, 8)) {
        return Err(schema("review identity"));
    }
    if table == Table::Pending
        && string(1).is_some_and(|state| !matches!(state, "filed" | "marked" | "service-pending"))
    {
        return Err(schema("pending state"));
    }
    if table == Table::GatewayMembers {
        validate_gateway_names(fields)?;
    }
    if table == Table::LearnedEvidence
        && string(3).is_some_and(|label| !matches!(label, "allow" | "refuse"))
    {
        return Err(schema("evidence label class"));
    }
    if table == Table::Approvals {
        for index in [5, 6] {
            if string(index).is_some_and(|digest| !crate::hex(digest, 64)) {
                return Err(schema("approval digest"));
            }
        }
        for index in [7, 8] {
            if let Some(Field::OptionalString(Some(value))) = fields.get(index)
                && !crate::hex(value, 64)
            {
                return Err(schema("approval optional digest"));
            }
        }
    }
    if table == Table::Operations && string(0).is_some_and(|id| !crate::hex(id, 32)) {
        return Err(schema("operation identity"));
    }
    if matches!(table, Table::Runs | Table::RunMembers) && string(0).is_some_and(str::is_empty) {
        return Err(schema("run identity"));
    }
    if table == Table::Payloads
        && let Some(role) = string(1)
    {
        let number = role
            .strip_prefix("body/")
            .or_else(|| role.strip_prefix("service-result/"));
        if !number.is_some_and(|number| {
            !number.is_empty()
                && (number == "0" || !number.starts_with('0'))
                && number.parse::<u64>().is_ok()
        }) {
            return Err(schema("payload role"));
        }
    }
    Ok(())
}

fn validate_gateway_names(fields: &[Field]) -> Result<(), Error> {
    let string = |index: usize| match fields.get(index) {
        Some(Field::String(value)) => Some(value.as_str()),
        _ => None,
    };
    if string(0).is_some_and(str::is_empty) {
        return Err(schema("gateway loop binding"));
    }
    if string(1).is_some_and(|id| !crate::hex(id, 64)) {
        return Err(schema("gateway identity"));
    }
    if string(2)
        .is_some_and(|state| !matches!(state, "filed" | "marked" | "service-pending" | "completed"))
    {
        return Err(schema("gateway member state"));
    }
    Ok(())
}

fn encode_fields(fields: &[Field]) -> Vec<u8> {
    let mut bytes = vec![1];
    for field in fields {
        match field {
            Field::String(value) => encode_string(value, &mut bytes),
            Field::Unsigned(value) => bytes.extend_from_slice(&value.to_be_bytes()),
            Field::OptionalString(None) => bytes.push(0),
            Field::OptionalString(Some(value)) => {
                bytes.push(1);
                encode_string(value, &mut bytes);
            }
        }
    }
    bytes
}

fn encode_string(value: &str, bytes: &mut Vec<u8>) {
    for byte in value.bytes() {
        if byte == 0 {
            bytes.extend_from_slice(&[0, 0xff]);
        } else {
            bytes.push(byte);
        }
    }
    bytes.extend_from_slice(&[0, 0]);
}

fn decode_string(rest: &mut &[u8]) -> Result<String, Error> {
    let mut bytes = Vec::new();
    loop {
        let first = *rest.first().ok_or_else(|| schema("unterminated string"))?;
        *rest = &rest[1..];
        if first != 0 {
            bytes.push(first);
            continue;
        }
        let second = *rest.first().ok_or_else(|| schema("unterminated string"))?;
        *rest = &rest[1..];
        match second {
            0 => break,
            0xff => bytes.push(0),
            _ => return Err(schema("invalid string escape")),
        }
    }
    String::from_utf8(bytes).map_err(|_| schema("key UTF-8"))
}

fn schema(detail: &'static str) -> Error {
    Error::new("request-store-schema", detail)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ´test:unit:typed-tuple-order-and-round-trip´
    #[test]
    fn typed_tuple_order_and_round_trip() {
        let a = Key::new(
            Table::Approvals,
            vec![
                Field::String("scope".into()),
                Field::String("loop".into()),
                Field::String("role".into()),
                Field::String("tool".into()),
                Field::String("d\0z".into()),
                Field::String("0".repeat(64)),
                Field::String("1".repeat(64)),
                Field::OptionalString(None),
                Field::OptionalString(Some("2".repeat(64))),
                Field::Unsigned(9),
                Field::String("event".into()),
            ],
        )
        .expect("typed fields");
        let bytes = a.encode();
        assert!(
            bytes
                .windows(4)
                .any(|window| window == [b'd', 0, 0xff, b'z'])
        );
        assert_eq!(Key::decode(Table::Approvals, &bytes), Ok(a.clone()));
        let mut present_fields = a.fields;
        present_fields[7] = Field::OptionalString(Some("3".repeat(64)));
        let present = Key::new(Table::Approvals, present_fields).expect("present optional");
        assert!(bytes < present.encode());
        let mut trailing = bytes;
        trailing.push(0);
        assert!(Key::decode(Table::Approvals, &trailing).is_err());
        assert!(Key::decode(Table::Approvals, &[2]).is_err());
        let id = "0".repeat(64);
        let number = |value| {
            Key::new(
                Table::History,
                vec![Field::String(id.clone()), Field::Unsigned(value)],
            )
            .expect("unsigned key")
        };
        assert!(number(0).encode() < number(u64::MAX).encode());
        assert_eq!(
            Key::decode(Table::History, &number(u64::MAX).encode()),
            Ok(number(u64::MAX))
        );
        let escaped =
            Key::new(Table::Runs, vec![Field::String("x\0y".into())]).expect("escaped string");
        let mut invalid_escape = escaped.encode();
        invalid_escape[3] = 1;
        assert!(Key::decode(Table::Runs, &invalid_escape).is_err());
    }

    /// ´test:unit:typed-prefix-bounds-keep-complete-fields-and-order´
    #[test]
    fn typed_prefix_bounds_keep_complete_fields_and_order() {
        let id = "0".repeat(64);
        let prefix = KeyPrefix::new(Table::History, vec![Field::String(id.clone())])
            .expect("history prefix");
        let (lower, upper) = prefix.bounds();
        for ordinal in [0, 1, u64::MAX] {
            let key = Key::new(
                Table::History,
                vec![Field::String(id.clone()), Field::Unsigned(ordinal)],
            )
            .expect("history key")
            .encode();
            assert!(lower <= key && key < upper);
        }
        let other = Key::new(
            Table::History,
            vec![Field::String("1".repeat(64)), Field::Unsigned(0)],
        )
        .expect("other request")
        .encode();
        assert!(other >= upper);
        let whole = KeyPrefix::new(Table::History, Vec::new()).expect("whole table");
        assert_eq!(whole.bounds(), (vec![1], vec![2]));
        assert!(KeyPrefix::new(Table::History, vec![Field::String("short".into())]).is_err());
        assert!(
            KeyPrefix::new(
                Table::Pending,
                vec![
                    Field::String("kind".into()),
                    Field::String("completed".into())
                ]
            )
            .is_err()
        );
        assert!(KeyPrefix::new(Table::Approvals, vec![Field::Unsigned(0)]).is_err());
    }
}
