//! The exact application rows of a newly initialized empty schema-1 store.

use std::collections::BTreeSet;

use serde_json::{Value, json};

use super::{Field, Key, NestedSchemas, Table, entry_charge};
use crate::{Error, hex};

const STATES: &[&str] = &[
    "filed",
    "marked",
    "triage-decided",
    "adjudicated",
    "service-pending",
    "completed",
];

fn field(value: &str) -> Field {
    Field::String(value.to_owned())
}

fn row(table: Table, fields: Vec<Field>, value: Value) -> Result<(Key, Value), Error> {
    Ok((Key::new(table, fields)?, value))
}

/// Build the fixed initial rows from the caller's registered kind names.
///
/// This builds values only; physical store creation belongs to the conversion
/// owner. The capacity total counts every row with nested totals normalized.
///
/// # Errors
/// Refuses a wrong identity, unknown or duplicate kind, or accounting overflow.
pub fn initial_rows(
    identity: &str,
    kinds: &[&str],
    domains: &dyn NestedSchemas,
) -> Result<Vec<(Key, Value)>, Error> {
    if !hex(identity, 32) {
        return Err(Error::new("request-store-schema", "initial store identity"));
    }
    let mut seen = BTreeSet::new();
    for kind in kinds {
        if !seen.insert(*kind) || domains.kind(kind).is_none() {
            return Err(Error::new(
                "request-store-schema",
                "initial registered kinds",
            ));
        }
    }
    let mut rows = vec![
        row(
            Table::Metadata,
            vec![field("identity")],
            json!({"schema":1,"store":identity}),
        )?,
        row(Table::Metadata, vec![field("generation")], json!(0))?,
        row(Table::Metadata, vec![field("approval-order")], json!(0))?,
        row(Table::Metadata, vec![field("policy-manifest")], Value::Null)?,
        row(
            Table::Policy,
            vec![field("mode"), field("loop"), field("")],
            json!({"settings":[]}),
        )?,
    ];
    for kind in kinds {
        for state in STATES {
            rows.push(row(
                Table::Policy,
                vec![field("counts"), field(kind), field(state)],
                json!(0),
            )?);
        }
    }
    let capacity = rows.len();
    rows.push(row(
        Table::Policy,
        vec![field("capacity"), field(""), field("")],
        json!({"live":0,"logical_bytes":0}),
    )?);
    rows.push(row(
        Table::Policy,
        vec![field("learned"), field(""), field("")],
        json!({"available":true,"reason":null,"group_count":0,"index_bytes":24}),
    )?);
    rows.push(row(
        Table::Policy,
        vec![field("publication"), field(""), field("")],
        json!({"generation":0,"pending":false}),
    )?);
    for phase in ["withdrawn", "withdrawal-failed", "repaired", "incomplete"] {
        rows.push(row(
            Table::Policy,
            vec![field("attempt"), field(phase), field("")],
            Value::Null,
        )?);
    }
    let total = rows.iter().try_fold(0_u64, |total, (key, value)| {
        total
            .checked_add(entry_charge(key, value)?)
            .ok_or_else(|| Error::new("request-store-schema", "initial charge overflow"))
    })?;
    rows[capacity].1["logical_bytes"] = Value::from(total);
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::serial::open::tests::FixtureDomains;

    /// ´test:unit:initial-rows-match-recorded-empty-set´
    #[allow(clippy::too_many_lines)] // Every fixed row is pinned in the same complete-set fixture.
    #[test]
    fn initial_rows_match_recorded_empty_set() {
        assert!(
            initial_rows(
                "00000000000000000000000000000000",
                &["permission-case", "permission-case"],
                &FixtureDomains
            )
            .is_err()
        );
        assert!(
            initial_rows(
                "00000000000000000000000000000000",
                &["unknown"],
                &FixtureDomains
            )
            .is_err()
        );
        let rows = initial_rows(
            "00000000000000000000000000000000",
            &[
                "gateway-proposal",
                "permission-case",
                "door-before-effect",
                "door-after-effect",
            ],
            &FixtureDomains,
        )
        .expect("initial rows");
        assert_eq!(rows.len(), 36);
        let capacity = rows
            .iter()
            .find(|(key, _)| {
                key.table() == Table::Policy
                    && key.fields == [field("capacity"), field(""), field("")]
            })
            .expect("capacity row");
        assert_eq!(capacity.1["logical_bytes"], 2706);
        assert_eq!(capacity.1["live"], 0);
        assert_eq!(
            rows.iter()
                .filter(|(key, _)| key.table() == Table::Metadata)
                .count(),
            4
        );
        let expected = [
            (
                Table::Metadata,
                vec![field("identity")],
                json!({"schema":1,"store":"00000000000000000000000000000000"}),
            ),
            (Table::Metadata, vec![field("generation")], json!(0)),
            (Table::Metadata, vec![field("approval-order")], json!(0)),
            (Table::Metadata, vec![field("policy-manifest")], Value::Null),
            (
                Table::Policy,
                vec![field("mode"), field("loop"), field("")],
                json!({"settings":[]}),
            ),
            (
                Table::Policy,
                vec![field("learned"), field(""), field("")],
                json!({"available":true,"reason":null,"group_count":0,"index_bytes":24}),
            ),
            (
                Table::Policy,
                vec![field("publication"), field(""), field("")],
                json!({"generation":0,"pending":false}),
            ),
        ];
        for (table, fields, value) in expected {
            let key = Key::new(table, fields).expect("fixed initial key");
            assert_eq!(
                rows.iter()
                    .find(|(candidate, _)| *candidate == key)
                    .map(|(_, value)| value),
                Some(&value)
            );
        }
        for kind in [
            "gateway-proposal",
            "permission-case",
            "door-before-effect",
            "door-after-effect",
        ] {
            for state in [
                "filed",
                "marked",
                "triage-decided",
                "adjudicated",
                "service-pending",
                "completed",
            ] {
                let key = Key::new(
                    Table::Policy,
                    vec![field("counts"), field(kind), field(state)],
                )
                .expect("kind counter key");
                assert_eq!(
                    rows.iter()
                        .find(|(candidate, _)| *candidate == key)
                        .map(|(_, value)| value),
                    Some(&json!(0))
                );
            }
        }
        for phase in ["withdrawn", "withdrawal-failed", "repaired", "incomplete"] {
            let key = Key::new(
                Table::Policy,
                vec![field("attempt"), field(phase), field("")],
            )
            .expect("attempt key");
            assert_eq!(
                rows.iter()
                    .find(|(candidate, _)| *candidate == key)
                    .map(|(_, value)| value),
                Some(&Value::Null)
            );
        }
        assert_eq!(
            rows.iter()
                .filter(|(key, _)| {
                    key.table() == Table::Policy && key.fields[0] == field("counts")
                })
                .count(),
            24
        );
        assert_eq!(
            rows.iter()
                .filter(|(key, value)| {
                    key.table() == Table::Policy
                        && key.fields[0] == field("attempt")
                        && value.is_null()
                })
                .count(),
            4
        );
    }
}
