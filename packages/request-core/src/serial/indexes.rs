//! Named index changes within the checked write transaction.

use std::collections::BTreeSet;

use serde_json::Value;

use super::{Field, Key, Mutation, Table};
use crate::Error;

fn name(value: &str) -> Field {
    Field::String(value.to_owned())
}

fn missing(table: Table) -> Error {
    Error::new(
        "request-store-integrity",
        format!("{} required reference absent", table.name()),
    )
}

fn conflict(detail: impl Into<String>) -> Error {
    Error::new("request-store-conflict", detail)
}

impl Mutation<'_> {
    /// Change one addressed current row after checking its preimage.
    ///
    /// The caller supplies the authorized domain transition. A well-formed
    /// proposed charge is ignored; the engine fills it from changed entries.
    /// Related history, memberships and summaries share this transaction.
    ///
    /// # Errors
    /// Refuses an occupied identity, changed preimage, invalid value or I/O.
    pub fn set_current(
        &mut self,
        id: &str,
        before: Option<&Value>,
        next: &Value,
    ) -> Result<(), Error> {
        self.guarded(|this| {
            let key = Key::new(Table::Requests, vec![name(id)])?;
            super::schema::validate_value(&key, next, this.domains)?;
            let prior_total = before
                .map(|value| {
                    value["logical_bytes"]
                        .as_u64()
                        .ok_or_else(|| conflict("prior request charge absent"))
                })
                .transpose()?
                .unwrap_or(0);
            let mut domain = next.clone();
            domain["logical_bytes"] = Value::from(prior_total);
            this.replace(&key, before, Some(&domain))
        })
    }

    /// Append the next immutable history entry for the current request.
    /// Its snapshot receives the request charge as of this event.
    ///
    /// # Errors
    /// Refuses a missing current row, a nonsequential ordinal, an occupied
    /// history key or invalid content.
    pub fn append_history(&mut self, id: &str, ordinal: u64, event: &Value) -> Result<(), Error> {
        self.guarded(|this| {
            let current_key = Key::new(Table::Requests, vec![name(id)])?;
            let current = this
                .row(&current_key)?
                .ok_or_else(|| missing(Table::Requests))?;
            if current["history_tip"].as_u64() != Some(ordinal) {
                return Err(conflict("current history tip differs"));
            }
            if ordinal > 0 {
                let previous =
                    Key::new(Table::History, vec![name(id), Field::Unsigned(ordinal - 1)])?;
                this.row(&previous)?
                    .ok_or_else(|| missing(Table::History))?;
            }
            let key = Key::new(Table::History, vec![name(id), Field::Unsigned(ordinal)])?;
            super::schema::validate_value(&key, event, this.domains)?;
            let prior_total = current["logical_bytes"]
                .as_u64()
                .ok_or_else(|| conflict("staged request charge absent"))?;
            let event_delta = this.event_charge_delta.get(id).copied().unwrap_or(0);
            let history_charge = super::entry_charge(&key, event)?;
            let total = i128::from(prior_total)
                .checked_add(event_delta)
                .and_then(|sum| sum.checked_add(i128::from(history_charge)))
                .and_then(|sum| u64::try_from(sum).ok())
                .ok_or_else(|| conflict("request charge overflow or underflow"))?;
            let mut final_current = current.clone();
            final_current["logical_bytes"] = Value::from(total);
            let mut final_event = event.clone();
            final_event["current"]["logical_bytes"] = Value::from(total);
            this.replace(&current_key, Some(&current), Some(&final_current))?;
            this.replace(&key, None, Some(&final_event))?;
            this.event_charge_delta.insert(id.to_owned(), 0);
            Ok(())
        })
    }

    /// Bind one complete run-scoped door alias to a permanent request identity.
    ///
    /// # Errors
    /// Refuses a wrong run or an occupied alias, including redirection.
    pub fn add_alias(&mut self, run: &str, legacy_id: &str, id: &str) -> Result<(), Error> {
        self.guarded(|this| {
            let current_key = Key::new(Table::Requests, vec![name(id)])?;
            let current = this
                .row(&current_key)?
                .ok_or_else(|| missing(Table::Requests))?;
            if current["run"] != run
                || !matches!(
                    current["kind"].as_str(),
                    Some("door-before-effect" | "door-after-effect")
                )
            {
                return Err(conflict("alias does not name this door request and run"));
            }
            let key = Key::new(
                Table::IdentityAliases,
                vec![name("door"), name(run), name(legacy_id)],
            )?;
            let value = serde_json::json!({"request_id":id});
            this.replace(&key, None, Some(&value))
        })
    }

    /// Bind a review identifier to the first history entry that records it.
    ///
    /// # Errors
    /// Refuses reused identifiers or a history entry without that review.
    pub fn add_review_id(&mut self, id: &str, review_id: &str, ordinal: u64) -> Result<(), Error> {
        self.guarded(|this| {
            let history_key = Key::new(Table::History, vec![name(id), Field::Unsigned(ordinal)])?;
            let history = this
                .row(&history_key)?
                .ok_or_else(|| missing(Table::History))?;
            if history["current"]["review"]["review_id"] != review_id {
                return Err(conflict("review identifier does not match history"));
            }
            let key = Key::new(Table::ReviewIds, vec![name(id), name(review_id)])?;
            let value = serde_json::json!({"ordinal":ordinal});
            this.replace(&key, None, Some(&value))
        })
    }

    /// Change a pending membership with its exact kind, state and filing time.
    ///
    /// # Errors
    /// Refuses a missing request for insertion, mismatched fields, an occupied
    /// membership or a removal without a checked member.
    pub fn set_pending(
        &mut self,
        kind: &str,
        state: &str,
        filed_ns: u64,
        id: &str,
        present: bool,
    ) -> Result<(), Error> {
        self.guarded(|this| {
            if present {
                let current_key = Key::new(Table::Requests, vec![name(id)])?;
                let current = this
                    .row(&current_key)?
                    .ok_or_else(|| missing(Table::Requests))?;
                if current["kind"] != kind
                    || current["state"] != state
                    || current["filed_ns"] != filed_ns
                {
                    return Err(conflict("pending membership differs from current request"));
                }
            }
            let key = Key::new(
                Table::Pending,
                vec![name(kind), name(state), Field::Unsigned(filed_ns), name(id)],
            )?;
            if present {
                this.replace(&key, None, Some(&Value::Null))
            } else {
                this.replace(&key, Some(&Value::Null), None)
            }
        })
    }

    /// Change one gateway proposal's checked loop and gateway membership.
    /// The caller validates the registered loop binding before this write.
    ///
    /// # Errors
    /// Refuses a member whose key differs from the checked request and body,
    /// an occupied membership, or a removal without a checked member.
    pub fn set_gateway_member(
        &mut self,
        loop_name: &str,
        gateway_id: &str,
        state: &str,
        filed_ns: u64,
        id: &str,
        present: bool,
    ) -> Result<(), Error> {
        self.guarded(|this| {
            let key = Key::new(
                Table::GatewayMembers,
                vec![
                    name(loop_name),
                    name(gateway_id),
                    name(state),
                    Field::Unsigned(filed_ns),
                    name(id),
                ],
            )?;
            if present {
                let request = this.request(id)?.ok_or_else(|| missing(Table::Requests))?;
                if super::mutation::gateway_member_key(&request.current, &request.body)?.as_ref()
                    != Some(&key)
                {
                    return Err(conflict(format!(
                        "gateway membership differs from current request: {id}"
                    )));
                }
                this.replace(&key, None, Some(&Value::Null))
            } else {
                this.replace(&key, Some(&Value::Null), None)
            }
        })
    }

    /// Keep a run's logical request membership, including after retirement.
    ///
    /// # Errors
    /// Refuses a missing request, wrong run or occupied membership.
    pub fn add_run_member(&mut self, run: &str, id: &str) -> Result<(), Error> {
        self.guarded(|this| {
            let current_key = Key::new(Table::Requests, vec![name(id)])?;
            let current = this
                .row(&current_key)?
                .ok_or_else(|| missing(Table::Requests))?;
            if current["run"] != run {
                return Err(conflict("run membership differs from current request"));
            }
            let key = Key::new(Table::RunMembers, vec![name(run), name(id)])?;
            this.replace(&key, None, Some(&Value::Null))
        })
    }

    /// Change a run's checked lifecycle and maintained summary row.
    /// Its proposed byte total is ignored and derived before commit.
    ///
    /// # Errors
    /// Refuses changed, damaged or invalid rows and engine failures.
    pub fn set_run(
        &mut self,
        run: &str,
        before: Option<&Value>,
        next: &Value,
    ) -> Result<(), Error> {
        self.guarded(|this| {
            let key = Key::new(Table::Runs, vec![name(run)])?;
            super::schema::validate_value(&key, next, this.domains)?;
            let prior_total = before
                .map(|value| {
                    value["logical_bytes"]
                        .as_u64()
                        .ok_or_else(|| conflict("prior run charge absent"))
                })
                .transpose()?
                .unwrap_or(0);
            let mut domain = next.clone();
            domain["logical_bytes"] = Value::from(prior_total);
            this.replace(&key, before, Some(&domain))
        })
    }

    /// Apply a checked delta to one initialized kind and state counter.
    ///
    /// # Errors
    /// Refuses a missing or damaged counter and arithmetic overflow or underflow.
    pub fn adjust_kind_count(&mut self, kind: &str, state: &str, delta: i64) -> Result<u64, Error> {
        self.guarded(|this| {
            let key = Key::new(Table::Policy, vec![name("counts"), name(kind), name(state)])?;
            let before = this.row(&key)?.ok_or_else(|| missing(Table::Policy))?;
            let old = before.as_u64().ok_or_else(|| missing(Table::Policy))?;
            let next = old
                .checked_add_signed(delta)
                .ok_or_else(|| conflict("kind and state counter overflow or underflow"))?;
            this.replace(&key, Some(&before), Some(&Value::from(next)))?;
            Ok(next)
        })
    }

    /// Apply a checked change to the initialized live-request count.
    ///
    /// # Errors
    /// Refuses a missing or damaged capacity row and arithmetic overflow or underflow.
    pub fn adjust_live_count(&mut self, delta: i64) -> Result<u64, Error> {
        self.guarded(|this| {
            let key = Key::new(Table::Policy, vec![name("capacity"), name(""), name("")])?;
            let before = this.row(&key)?.ok_or_else(|| missing(Table::Policy))?;
            let live = before["live"]
                .as_u64()
                .ok_or_else(|| missing(Table::Policy))?;
            let next_live = live
                .checked_add_signed(delta)
                .ok_or_else(|| conflict("live-request count overflow or underflow"))?;
            let mut next = before.clone();
            next["live"] = Value::from(next_live);
            this.replace(&key, Some(&before), Some(&next))?;
            Ok(next_live)
        })
    }

    /// Reserve the next permission-journal source order in this transaction.
    ///
    /// # Errors
    /// Refuses missing or damaged metadata and arithmetic overflow.
    pub fn allocate_approval_order(&mut self) -> Result<u64, Error> {
        self.guarded(|this| {
            let key = Key::new(Table::Metadata, vec![name("approval-order")])?;
            let before = this.row(&key)?.ok_or_else(|| missing(Table::Metadata))?;
            let order = before.as_u64().ok_or_else(|| missing(Table::Metadata))?;
            let next = order
                .checked_add(1)
                .ok_or_else(|| conflict("approval order overflow"))?;
            this.replace(&key, Some(&before), Some(&Value::from(next)))?;
            Ok(order)
        })
    }

    /// Add or consume one selected approval under its complete match tuple.
    ///
    /// The domain owner supplies the match and validates eligibility. The
    /// source and disposition references must already be checked history rows.
    ///
    /// # Errors
    /// Refuses a wrong key, missing reference, changed preimage or invalid row.
    pub fn change_approval(
        &mut self,
        key: &Key,
        before: Option<&Value>,
        next: Option<&Value>,
    ) -> Result<(), Error> {
        self.guarded(|this| {
            if key.table() != Table::Approvals {
                return Err(conflict("approval key has another table"));
            }
            for value in before.into_iter().chain(next) {
                for field in ["source", "disposition"] {
                    let reference = &value[field];
                    let id = reference["request_id"]
                        .as_str()
                        .ok_or_else(|| conflict("approval reference identity"))?;
                    let ordinal = reference["ordinal"]
                        .as_u64()
                        .ok_or_else(|| conflict("approval reference ordinal"))?;
                    let history =
                        Key::new(Table::History, vec![name(id), Field::Unsigned(ordinal)])?;
                    let event = this.row(&history)?.ok_or_else(|| missing(Table::History))?;
                    if event["journal"].is_null() {
                        return Err(conflict("approval reference has no journal evidence"));
                    }
                }
            }
            this.replace(key, before, next)
        })
    }

    /// Change the indexed unfinished work for one request.
    ///
    /// # Errors
    /// Refuses an absent request or changed preimage. The domain owner verifies
    /// that no work remains before it removes this derived membership.
    pub fn change_unresolved(
        &mut self,
        id: &str,
        before: Option<&Value>,
        next: Option<&Value>,
    ) -> Result<(), Error> {
        self.guarded(|this| {
            let current = Key::new(Table::Requests, vec![name(id)])?;
            this.row(&current)?
                .ok_or_else(|| missing(Table::Requests))?;
            let key = Key::new(Table::Unresolved, vec![name(id)])?;
            this.replace(&key, before, next)
        })
    }

    /// Change one retained shape membership.
    ///
    /// # Errors
    /// Refuses a missing request for insertion, an occupied member or removal
    /// without its checked prior value.
    pub fn set_shape_member(
        &mut self,
        class: &str,
        operation: &str,
        shape: &str,
        id: &str,
        present: bool,
    ) -> Result<(), Error> {
        self.guarded(|this| {
            if present {
                let current = Key::new(Table::Requests, vec![name(id)])?;
                this.row(&current)?
                    .ok_or_else(|| missing(Table::Requests))?;
            }
            let key = Key::new(
                Table::ShapeMembers,
                vec![name(class), name(operation), name(shape), name(id)],
            )?;
            if present {
                this.replace(&key, None, Some(&Value::Null))
            } else {
                this.replace(&key, Some(&Value::Null), None)
            }
        })
    }

    /// Change one maintained shape summary after checking its old value.
    ///
    /// The domain owner supplies the old and new bounded learned evidence.
    ///
    /// # Errors
    /// Refuses changed, damaged or invalid summary values.
    pub fn set_shape(
        &mut self,
        class: &str,
        operation: &str,
        shape: &str,
        before: Option<&Value>,
        next: &Value,
    ) -> Result<(), Error> {
        self.guarded(|this| {
            let key = Key::new(
                Table::Shapes,
                vec![name(class), name(operation), name(shape)],
            )?;
            this.replace(&key, before, Some(next))
        })
    }

    /// Retain the source of one owner label as immutable learned evidence.
    ///
    /// # Errors
    /// Refuses an absent source history row or occupied evidence identity.
    pub fn add_learned_evidence(
        &mut self,
        class: &str,
        operation: &str,
        shape: &str,
        label_class: &str,
        id: &str,
        source_ordinal: u64,
    ) -> Result<(), Error> {
        self.guarded(|this| {
            let source = Key::new(
                Table::History,
                vec![name(id), Field::Unsigned(source_ordinal)],
            )?;
            this.row(&source)?.ok_or_else(|| missing(Table::History))?;
            let key = Key::new(
                Table::LearnedEvidence,
                vec![
                    name(class),
                    name(operation),
                    name(shape),
                    name(label_class),
                    name(id),
                ],
            )?;
            let value = serde_json::json!({"source":{"request_id":id,"ordinal":source_ordinal}});
            this.replace(&key, None, Some(&value))
        })
    }

    /// Change one class summary under its stable name.
    /// Its proposed byte total is ignored and derived before commit.
    ///
    /// # Errors
    /// Refuses changed, damaged or invalid summary values.
    pub fn set_class_summary(
        &mut self,
        class: &str,
        before: Option<&Value>,
        next: &Value,
    ) -> Result<(), Error> {
        self.guarded(|this| {
            let key = Key::new(Table::Policy, vec![name("class"), name(class), name("")])?;
            super::schema::validate_value(&key, next, this.domains)?;
            let prior_total = before
                .map(|value| {
                    value["logical_bytes"]
                        .as_u64()
                        .ok_or_else(|| conflict("prior class charge absent"))
                })
                .transpose()?
                .unwrap_or(0);
            let mut domain = next.clone();
            domain["logical_bytes"] = Value::from(prior_total);
            this.replace(&key, before, Some(&domain))
        })
    }

    /// Change loop or class mode settings without a separate row revision.
    ///
    /// # Errors
    /// Refuses an unknown family, changed preimage or invalid settings.
    pub fn set_mode(
        &mut self,
        class: Option<&str>,
        before: Option<&Value>,
        next: &Value,
    ) -> Result<(), Error> {
        self.guarded(|this| {
            if let Some(class) = class {
                let summary = Key::new(Table::Policy, vec![name("class"), name(class), name("")])?;
                this.row(&summary)?.ok_or_else(|| missing(Table::Policy))?;
            }
            let (name_field, detail) = class.map_or(("loop", ""), |class| ("class", class));
            let key = Key::new(
                Table::Policy,
                vec![name("mode"), name(name_field), name(detail)],
            )?;
            this.replace(&key, before, Some(next))
        })
    }

    /// Insert one immutable named payload, checked by its domain owner.
    ///
    /// # Errors
    /// Refuses a reused identity or invalid payload.
    pub fn add_payload(&mut self, id: &str, role: &str, value: &Value) -> Result<(), Error> {
        self.guarded(|this| {
            let key = Key::new(Table::Payloads, vec![name(id), name(role)])?;
            this.replace(&key, None, Some(value))
        })
    }

    /// Record one durable operation outcome without reusing its identity.
    ///
    /// Each referenced final history entry must already be present in this
    /// transaction. The caller supplies the input's named-request ordering.
    ///
    /// # Errors
    /// Refuses reused identity, invalid outcome order, absent history or
    /// invalid nested input and result values.
    pub fn add_operation(
        &mut self,
        id: &str,
        value: &Value,
        named_requests: &[String],
    ) -> Result<(), Error> {
        self.guarded(|this| {
            let outcomes = value["outcomes"]
                .as_array()
                .ok_or_else(|| conflict("operation outcomes"))?;
            let generation_key = Key::new(Table::Metadata, vec![name("generation")])?;
            let generation = this
                .row(&generation_key)?
                .and_then(|value| value.as_u64())
                .and_then(|generation| generation.checked_add(1))
                .ok_or_else(|| missing(Table::Metadata))?;
            if value["generation"] != generation {
                return Err(conflict("operation generation differs"));
            }
            let mut first_named = Vec::new();
            for name in named_requests {
                if !first_named.contains(name) {
                    first_named.push(name.clone());
                }
            }
            let actual: Vec<_> = outcomes
                .iter()
                .filter_map(|outcome| outcome["request_id"].as_str())
                .collect();
            let unique: BTreeSet<_> = actual.iter().copied().collect();
            if actual.len() != outcomes.len()
                || unique.len() != actual.len()
                || first_named
                    .iter()
                    .any(|name| !unique.contains(name.as_str()))
            {
                return Err(conflict(
                    "operation outcomes do not cover unique named requests",
                ));
            }
            let mut expected = Vec::new();
            for name in &first_named {
                if outcomes
                    .iter()
                    .any(|outcome| outcome["request_id"] == *name)
                {
                    expected.push(name.clone());
                }
            }
            let mut remaining: Vec<_> = outcomes
                .iter()
                .filter_map(|outcome| outcome["request_id"].as_str())
                .filter(|name| !first_named.iter().any(|named| named == name))
                .map(str::to_owned)
                .collect();
            remaining.sort();
            expected.extend(remaining);
            if actual != expected.iter().map(String::as_str).collect::<Vec<_>>() {
                return Err(conflict("operation outcome order"));
            }
            for outcome in outcomes {
                let request = outcome["request_id"]
                    .as_str()
                    .ok_or_else(|| conflict("operation outcome identity"))?;
                let ordinal = outcome["ordinal"]
                    .as_u64()
                    .ok_or_else(|| conflict("operation outcome ordinal"))?;
                let history = Key::new(
                    Table::History,
                    vec![name(request), Field::Unsigned(ordinal)],
                )?;
                let event = this.row(&history)?.ok_or_else(|| missing(Table::History))?;
                if event["operation_id"] != id {
                    return Err(conflict(
                        "operation outcome names another operation's history",
                    ));
                }
                let current_key = Key::new(Table::Requests, vec![name(request)])?;
                let current = this
                    .row(&current_key)?
                    .ok_or_else(|| missing(Table::Requests))?;
                if current["history_tip"] != ordinal {
                    return Err(conflict("operation outcome is not the final history entry"));
                }
            }
            let key = Key::new(Table::Operations, vec![name(id)])?;
            this.replace(&key, None, Some(value))
        })
    }
}

#[cfg(test)]
mod tests {
    use std::fs::File;

    use redb::ReadableTable as _;
    use serde_json::json;

    use super::*;
    use crate::serial::open::{
        open,
        tests::{FixtureDomains, fixture},
    };
    use crate::serial::{
        DomainValue, KeyPrefix, NestedSchemas, PermissionEscalation, PermissionFollowup, checked,
        envelope,
    };

    fn current(id: &str, state: &str, tip: u64) -> Value {
        let mut current = json!({
            "id":id,"kind":"permission-case","worker":"actor","run":"run",
            "filed_ns":1,"state":state,"waiter_gone":false,"body":"body/0",
            "decision":null,"decision_state":null,"review":null,"service_claim":null,
            "service_result":null,"history_tip":tip,"logical_bytes":0
        });
        if state == "triage-decided" {
            current["decision"] = json!({"answer":{},"reason":"review"});
            current["decision_state"] = json!(state);
        }
        current
    }

    fn history(operation: &str, previous: Option<u64>, current: &Value) -> Value {
        json!({"operation_id":operation,"previous":previous,"current":current,"journal":null})
    }

    /// ´test:unit:stored-domain-values-refuse-stale-checksums´
    #[test]
    fn stored_domain_values_refuse_stale_checksums() {
        let identity = "00000000000000000000000000000000";
        let id = "0".repeat(64);
        let cases = [
            (
                Key::new(Table::Payloads, vec![name(&id), name("body/0")]).expect("body key"),
                json!({"field":"first"}),
                json!({"field":"other"}),
            ),
            (
                Key::new(Table::Requests, vec![name(&id)]).expect("current key"),
                current(&id, "triage-decided", 0),
                {
                    let mut changed = current(&id, "triage-decided", 0);
                    changed["decision"]["reason"] = json!("changed");
                    changed
                },
            ),
            (
                Key::new(Table::History, vec![name(&id), Field::Unsigned(0)]).expect("history key"),
                history(&"1".repeat(32), None, &current(&id, "filed", 0)),
                history(&"2".repeat(32), None, &current(&id, "filed", 0)),
            ),
        ];
        for (key, original, changed) in cases {
            let original_bytes = serde_json::to_vec(&original).expect("original JSON");
            let changed_bytes = serde_json::to_vec(&changed).expect("changed JSON");
            let stored =
                envelope(identity, &key, &original, &FixtureDomains).expect("valid original row");
            envelope(identity, &key, &changed, &FixtureDomains).expect("valid changed row");
            let mut altered = stored[..36].to_vec();
            altered.extend_from_slice(&changed_bytes);
            assert_ne!(original_bytes, changed_bytes);
            let error = checked(
                identity,
                key.table(),
                &key.encode(),
                &altered,
                &FixtureDomains,
            )
            .expect_err("domain-valid alteration with stale checksum");
            assert_eq!(error.class, "request-store-integrity");
            assert!(error.detail.contains("checksum"));
        }
    }

    fn charged_transition(previous: &Value, next: &mut Value, operation: &str) -> u64 {
        let id = next["id"].as_str().expect("fixture id");
        let ordinal = next["history_tip"].as_u64().expect("fixture ordinal");
        let current_key = Key::new(Table::Requests, vec![name(id)]).expect("current key");
        let history_key = Key::new(Table::History, vec![name(id), Field::Unsigned(ordinal)])
            .expect("history key");
        let before = super::super::entry_charge(&current_key, previous).expect("before charge");
        let after = super::super::entry_charge(&current_key, next).expect("after charge");
        let event = history(operation, Some(ordinal - 1), next);
        let event_charge = super::super::entry_charge(&history_key, &event).expect("event charge");
        let charge = i128::from(previous["logical_bytes"].as_u64().expect("prior charge"))
            + i128::from(after)
            - i128::from(before)
            + i128::from(event_charge);
        let charge = u64::try_from(charge).expect("next charge");
        next["logical_bytes"] = json!(charge);
        charge
    }

    fn shape_summary(requests: u64) -> Value {
        json!({
            "counts":{
                "requests":requests,"would_allow":0,"would_refuse":0,"would_undecided":0,
                "would_refer":0,"labels_allow":0,"labels_refuse":0,"agreements":0,
                "corrections":0,"labels_after_undecided":0,"labels_after_refer":0,
                "effect_completed":0,"effect_refused":0,"effect_interrupted":0,
                "effect_not_started":0,"effect_incomplete":0,"effect_unknown":0,"effect_pending":0
            },
            "learned":{"allow":0,"refuse":0,"history":[],"citations":[]}
        })
    }

    fn filed_fixture() -> (tempfile::TempDir, super::super::Opened, String, Value) {
        let temp = tempfile::tempdir().expect("fixture root");
        fixture(temp.path());
        let root = File::open(temp.path()).expect("root descriptor");
        let opened = open(&root).expect("fixture open");
        let id = "0".repeat(64);
        let mut filed = current(&id, "filed", 0);
        let operation = "1".repeat(32);
        let current_key = Key::new(Table::Requests, vec![name(&id)]).expect("current key");
        let body_key =
            Key::new(Table::Payloads, vec![name(&id), name("body/0")]).expect("body key");
        let history_key =
            Key::new(Table::History, vec![name(&id), Field::Unsigned(0)]).expect("history key");
        let charge = super::super::entry_charge(&current_key, &filed).expect("current charge")
            + super::super::entry_charge(&body_key, &json!({})).expect("body charge")
            + super::super::entry_charge(&history_key, &history(&operation, None, &filed))
                .expect("history charge");
        filed["logical_bytes"] = json!(charge);
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        write.add_payload(&id, "body/0", &json!({})).expect("body");
        write.set_current(&id, None, &filed).expect("current");
        write
            .append_history(&id, 0, &history(&operation, None, &filed))
            .expect("history");
        write
            .set_pending("permission-case", "filed", 1, &id, true)
            .expect("pending");
        write.add_run_member("run", &id).expect("run member");
        write
            .set_run(
                "run",
                None,
                &json!({"state":"live","custody":".launch-run","live":1,"pending":1,"corrections":0,"unpublished":0,"logical_bytes":charge}),
            )
            .expect("run charge");
        write
            .adjust_kind_count("permission-case", "filed", 1)
            .expect("count");
        assert_eq!(write.commit(), Ok(1));
        (temp, opened, id, filed)
    }

    /// ´test:unit:gateway-membership-follows-state-and-refuses-missing-final-member´
    #[test]
    #[allow(clippy::too_many_lines)] // One fixture follows the same proposal through every state.
    fn gateway_membership_follows_state_and_refuses_missing_final_member() {
        let temp = tempfile::tempdir().expect("fixture root");
        fixture(temp.path());
        let root = File::open(temp.path()).expect("root descriptor");
        let opened = open(&root).expect("fixture open");
        let id = "a".repeat(64);
        let gateway = "b".repeat(64);
        let body = json!({"loop_name":"alpha","gateway_id":gateway});
        let mut filed = current(&id, "filed", 0);
        filed["kind"] = json!("gateway-proposal");
        let (first_event, _) =
            super::super::open::tests::charged_initial(&mut filed, &body, &"1".repeat(32));
        let mut write = opened.begin_mutation(&FixtureDomains).expect("file write");
        write.add_payload(&id, "body/0", &body).expect("body");
        write.set_current(&id, None, &filed).expect("current");
        write.append_history(&id, 0, &first_event).expect("history");
        write
            .set_pending("gateway-proposal", "filed", 1, &id, true)
            .expect("pending");
        write.add_run_member("run", &id).expect("run member");
        write
            .set_gateway_member("alpha", &gateway, "filed", 1, &id, true)
            .expect("gateway member");
        write.set_run("run", None, &json!({"state":"live","custody":".launch-run","live":1,"pending":1,"corrections":0,"unpublished":0,"logical_bytes":0}))
            .expect("run");
        write
            .adjust_kind_count("gateway-proposal", "filed", 1)
            .expect("count");
        assert_eq!(write.commit(), Ok(1));

        let mut write = opened
            .begin_mutation(&FixtureDomains)
            .expect("withdrawal write");
        let before = write
            .request(&id)
            .expect("checked request")
            .expect("current")
            .current;
        let mut withdrawn = before.clone();
        withdrawn["waiter_gone"] = json!(true);
        withdrawn["history_tip"] = json!(1);
        write
            .set_current(&id, Some(&before), &withdrawn)
            .expect("withdrawn current");
        write
            .append_history(&id, 1, &history(&"2".repeat(32), Some(0), &withdrawn))
            .expect("withdrawn history");
        assert_eq!(write.commit(), Ok(2));
        let checked = opened
            .begin_mutation(&FixtureDomains)
            .expect("withdrawal read");
        let filed_key = Key::new(
            Table::GatewayMembers,
            vec![
                name("alpha"),
                name(&gateway),
                name("filed"),
                Field::Unsigned(1),
                name(&id),
            ],
        )
        .expect("filed member key");
        assert_eq!(checked.row(&filed_key), Ok(Some(Value::Null)));
        assert_eq!(
            checked
                .request(&id)
                .expect("request")
                .expect("current")
                .current["waiter_gone"],
            true
        );
        drop(checked);

        let mut write = opened.begin_mutation(&FixtureDomains).expect("state write");
        let before = write
            .request(&id)
            .expect("checked request")
            .expect("current")
            .current;
        let mut marked = before.clone();
        marked["state"] = json!("marked");
        marked["history_tip"] = json!(2);
        write
            .set_current(&id, Some(&before), &marked)
            .expect("marked current");
        write
            .append_history(&id, 2, &history(&"3".repeat(32), Some(1), &marked))
            .expect("marked history");
        write
            .set_pending("gateway-proposal", "filed", 1, &id, false)
            .expect("old pending");
        write
            .set_pending("gateway-proposal", "marked", 1, &id, true)
            .expect("new pending");
        write
            .set_gateway_member("alpha", &gateway, "filed", 1, &id, false)
            .expect("old gateway member");
        write
            .set_gateway_member("alpha", &gateway, "marked", 1, &id, true)
            .expect("new gateway member");
        write
            .adjust_kind_count("gateway-proposal", "filed", -1)
            .expect("old count");
        write
            .adjust_kind_count("gateway-proposal", "marked", 1)
            .expect("new count");
        assert_eq!(write.commit(), Ok(3));

        let mut write = opened.begin_mutation(&FixtureDomains).expect("claim write");
        let before = write
            .request(&id)
            .expect("checked request")
            .expect("current")
            .current;
        let mut pending = before.clone();
        pending["state"] = json!("service-pending");
        pending["decision"] = json!({"answer":{},"reason":"approved"});
        pending["decision_state"] = json!("triage-decided");
        pending["service_claim"] = json!("claim");
        pending["history_tip"] = json!(3);
        write
            .set_current(&id, Some(&before), &pending)
            .expect("pending current");
        write
            .append_history(&id, 3, &history(&"4".repeat(32), Some(2), &pending))
            .expect("pending history");
        write
            .set_pending("gateway-proposal", "marked", 1, &id, false)
            .expect("old pending");
        write
            .set_pending("gateway-proposal", "service-pending", 1, &id, true)
            .expect("new pending");
        write
            .set_gateway_member("alpha", &gateway, "marked", 1, &id, false)
            .expect("old gateway member");
        write
            .set_gateway_member("alpha", &gateway, "service-pending", 1, &id, true)
            .expect("new gateway member");
        write
            .adjust_kind_count("gateway-proposal", "marked", -1)
            .expect("old count");
        write
            .adjust_kind_count("gateway-proposal", "service-pending", 1)
            .expect("new count");
        assert_eq!(write.commit(), Ok(4));

        let mut write = opened
            .begin_mutation(&FixtureDomains)
            .expect("completion write");
        let before = write
            .request(&id)
            .expect("checked request")
            .expect("current")
            .current;
        let mut completed = before.clone();
        completed["state"] = json!("completed");
        completed["service_result"] = json!("service-result/4");
        completed["history_tip"] = json!(4);
        write
            .add_payload(&id, "service-result/4", &json!({}))
            .expect("result");
        write
            .set_current(&id, Some(&before), &completed)
            .expect("completed current");
        write
            .append_history(&id, 4, &history(&"5".repeat(32), Some(3), &completed))
            .expect("completed history");
        write
            .set_pending("gateway-proposal", "service-pending", 1, &id, false)
            .expect("old pending");
        write
            .set_gateway_member("alpha", &gateway, "service-pending", 1, &id, false)
            .expect("old gateway member");
        write
            .set_gateway_member("alpha", &gateway, "completed", 1, &id, true)
            .expect("completed gateway member");
        let run_key = Key::new(Table::Runs, vec![name("run")]).expect("run key");
        let run_before = write.row(&run_key).expect("run read").expect("run row");
        let mut run_after = run_before.clone();
        run_after["pending"] = json!(0);
        write
            .set_run("run", Some(&run_before), &run_after)
            .expect("run summary");
        write
            .adjust_kind_count("gateway-proposal", "service-pending", -1)
            .expect("old count");
        write
            .adjust_kind_count("gateway-proposal", "completed", 1)
            .expect("new count");
        assert_eq!(write.commit(), Ok(5));

        let reader = crate::serial::open_read_only(&root).expect("read-only store");
        let kinds = [crate::Kind {
            name: "gateway-proposal",
            service: true,
            body: Value::is_object,
            answer: |_, value| value.is_object(),
        }];
        let all_states = KeyPrefix::new(Table::GatewayMembers, vec![name("alpha"), name(&gateway)])
            .expect("all-state prefix");
        let due = std::time::Instant::now() + std::time::Duration::from_secs(30);
        let page = reader
            .index_page(&all_states, None, &kinds, &FixtureDomains, due)
            .expect("all-state page");
        assert_eq!(page.members.len(), 1);
        assert_eq!(page.members[0].request.current["state"], "completed");
        let pending_prefix = KeyPrefix::new(
            Table::GatewayMembers,
            vec![name("alpha"), name(&gateway), name("service-pending")],
        )
        .expect("pending prefix");
        assert_eq!(
            reader
                .index_page(&pending_prefix, None, &kinds, &FixtureDomains, due)
                .expect("pending page")
                .members
                .len(),
            0
        );
        drop(reader);

        let mut refused = opened
            .begin_mutation(&FixtureDomains)
            .expect("refused write");
        refused
            .set_gateway_member("alpha", &gateway, "completed", 1, &id, false)
            .expect("removed last member");
        let error = refused.commit().expect_err("final member required");
        assert_eq!(error.class, "request-store-conflict");
        assert!(error.detail.contains(&id));
        let checked = opened
            .begin_mutation(&FixtureDomains)
            .expect("read after refusal");
        assert_eq!(
            checked
                .request(&id)
                .expect("request")
                .expect("current")
                .current["state"],
            "completed"
        );
        let key = Key::new(
            Table::GatewayMembers,
            vec![
                name("alpha"),
                name(&gateway),
                name("completed"),
                Field::Unsigned(1),
                name(&id),
            ],
        )
        .expect("member key");
        assert_eq!(checked.row(&key), Ok(Some(Value::Null)));
    }

    /// ´test:unit:malformed-proposed-charges-refuse-before-staging´
    #[test]
    fn malformed_proposed_charges_refuse_before_staging() {
        let temp = tempfile::tempdir().expect("fixture root");
        fixture(temp.path());
        let root = File::open(temp.path()).expect("root descriptor");
        let opened = open(&root).expect("fixture open");
        let id = "0".repeat(64);
        let mut malformed = current(&id, "filed", 0);
        malformed["logical_bytes"] = json!("wrong");
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        let error = write
            .set_current(&id, None, &malformed)
            .expect_err("malformed current total");
        assert_eq!(error.class, "request-store-schema");
        drop(write);

        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        write
            .set_current(&id, None, &current(&id, "filed", 0))
            .expect("valid current");
        let error = write
            .append_history(&id, 0, &history(&"1".repeat(32), None, &malformed))
            .expect_err("malformed history snapshot total");
        assert_eq!(error.class, "request-store-schema");
        drop(write);
        assert_eq!(opened.generation(), Ok(0));
        let key = Key::new(Table::Requests, vec![name(&id)]).expect("request key");
        assert_eq!(opened.row(&key, &FixtureDomains), Ok(None));
    }

    /// ´test:unit:filing-run-move-refuses-whole-batch´
    #[allow(clippy::too_many_lines)] // The two members and their unchanged durable rows are one atomic refusal.
    #[test]
    fn filing_run_move_refuses_whole_batch() {
        let (_temp, opened, id, filed) = filed_fixture();
        let second_id = "a".repeat(64);
        let operation = "2".repeat(32);
        let mut moved = current(&id, "filed", 1);
        moved["run"] = json!("run2");
        let moved_charge = charged_transition(&filed, &mut moved, &operation);
        let mut second = current(&second_id, "filed", 0);
        let (second_history, second_charge) =
            super::super::open::tests::charged_initial(&mut second, &json!({}), &operation);
        let prior_run = json!({"state":"live","custody":".launch-run","live":1,"pending":1,"corrections":0,"unpublished":0,"logical_bytes":filed["logical_bytes"]});
        let remaining_run = json!({"state":"live","custody":".launch-run","live":1,"pending":1,"corrections":0,"unpublished":0,"logical_bytes":second_charge});
        let next_run = json!({"state":"live","custody":".launch-run2","live":1,"pending":1,"corrections":0,"unpublished":0,"logical_bytes":moved_charge});
        let capacity = Key::new(Table::Policy, vec![name("capacity"), name(""), name("")])
            .expect("capacity key");
        let count = Key::new(
            Table::Policy,
            vec![name("counts"), name("permission-case"), name("filed")],
        )
        .expect("kind and state key");
        let capacity_before = opened.row(&capacity, &FixtureDomains).expect("capacity");
        let count_before = opened.row(&count, &FixtureDomains).expect("count");

        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        write
            .set_current(&id, Some(&filed), &moved)
            .expect("move current");
        write
            .append_history(&id, 1, &history(&operation, Some(0), &moved))
            .expect("move history");
        write.add_run_member("run2", &id).expect("new run member");
        write
            .add_payload(&second_id, "body/0", &json!({}))
            .expect("second body");
        write
            .set_current(&second_id, None, &second)
            .expect("second current");
        write
            .append_history(&second_id, 0, &second_history)
            .expect("second history");
        write
            .set_pending("permission-case", "filed", 1, &second_id, true)
            .expect("second pending");
        write
            .add_run_member("run", &second_id)
            .expect("second run member");
        write
            .set_run("run", Some(&prior_run), &remaining_run)
            .expect("remaining run summary");
        write
            .set_run("run2", None, &next_run)
            .expect("next run summary");
        write.adjust_live_count(1).expect("second live count");
        write
            .adjust_kind_count("permission-case", "filed", 1)
            .expect("second kind count");
        let error = write.commit().expect_err("filing run move refuses batch");
        assert_eq!(error.class, "request-store-conflict");
        assert_eq!(error.detail, format!("filing run changed: {id}"));

        let first_key = Key::new(Table::Requests, vec![name(&id)]).expect("first key");
        let second_key = Key::new(Table::Requests, vec![name(&second_id)]).expect("second key");
        let first_history = Key::new(Table::History, vec![name(&id), Field::Unsigned(1)])
            .expect("first new history key");
        let second_history_key =
            Key::new(Table::History, vec![name(&second_id), Field::Unsigned(0)])
                .expect("second history key");
        let moved_member =
            Key::new(Table::RunMembers, vec![name("run2"), name(&id)]).expect("moved member key");
        let second_member = Key::new(Table::RunMembers, vec![name("run"), name(&second_id)])
            .expect("second member key");
        let second_pending = Key::new(
            Table::Pending,
            vec![
                name("permission-case"),
                name("filed"),
                Field::Unsigned(1),
                name(&second_id),
            ],
        )
        .expect("second pending key");
        let old_run = Key::new(Table::Runs, vec![name("run")]).expect("old run key");
        let new_run = Key::new(Table::Runs, vec![name("run2")]).expect("new run key");
        assert_eq!(opened.row(&first_key, &FixtureDomains), Ok(Some(filed)));
        assert_eq!(opened.row(&second_key, &FixtureDomains), Ok(None));
        assert_eq!(opened.row(&first_history, &FixtureDomains), Ok(None));
        assert_eq!(opened.row(&second_history_key, &FixtureDomains), Ok(None));
        assert_eq!(opened.row(&moved_member, &FixtureDomains), Ok(None));
        assert_eq!(opened.row(&second_member, &FixtureDomains), Ok(None));
        assert_eq!(opened.row(&second_pending, &FixtureDomains), Ok(None));
        assert_eq!(opened.row(&old_run, &FixtureDomains), Ok(Some(prior_run)));
        assert_eq!(opened.row(&new_run, &FixtureDomains), Ok(None));
        assert_eq!(opened.row(&capacity, &FixtureDomains), Ok(capacity_before));
        assert_eq!(opened.row(&count, &FixtureDomains), Ok(count_before));
        assert_eq!(opened.generation(), Ok(1));
    }

    /// ´test:unit:changed-counter-and-run-pending-summary-follow-the-batch´
    #[test]
    fn changed_counter_and_run_pending_summary_follow_the_batch() {
        let (_temp, opened, _id, _) = filed_fixture();
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        assert_eq!(
            write.adjust_kind_count("permission-case", "filed", -1),
            Ok(0)
        );
        let error = write.commit().expect_err("counter needs a request change");
        assert_eq!(
            error.detail,
            "kind and state counter differs from changed requests"
        );

        let run_key = Key::new(Table::Runs, vec![name("run")]).expect("run key");
        let prior = opened
            .row(&run_key, &FixtureDomains)
            .expect("checked run")
            .expect("run row");
        let mut wrong = prior.clone();
        wrong["pending"] = json!(0);
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        write
            .set_run("run", Some(&prior), &wrong)
            .expect("structurally valid run");
        let error = write
            .commit()
            .expect_err("pending needs a membership change");
        assert_eq!(
            error.detail,
            "run pending count differs from changed requests"
        );
        assert_eq!(opened.generation(), Ok(1));
    }

    /// ´test:unit:history-beyond-final-tip-refuses´
    #[test]
    fn history_beyond_final_tip_refuses() {
        let (_temp, opened, id, filed) = filed_fixture();
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        let later = current(&id, "filed", 1);
        write
            .set_current(&id, Some(&filed), &later)
            .expect("advance current");
        write
            .append_history(&id, 1, &history(&"2".repeat(32), Some(0), &later))
            .expect("later history");
        let current_key = Key::new(Table::Requests, vec![name(&id)]).expect("current key");
        let staged = write
            .checked_row(&current_key)
            .expect("checked staged current")
            .expect("staged current");
        write
            .set_current(&id, Some(&staged), &filed)
            .expect("restore prior current");
        let error = write.commit().expect_err("history after final tip refuses");
        assert_eq!(error.class, "request-store-conflict");
        assert_eq!(error.detail, "changed history exceeds final tip");
        assert_eq!(opened.generation(), Ok(1));
    }

    /// ´test:unit:request-charge-refuses-unaccounted-retained-payload´
    #[test]
    fn request_charge_refuses_unaccounted_retained_payload() {
        let (_temp, opened, id, _) = filed_fixture();
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        write
            .add_payload(&id, "body/1", &json!({"retained":true}))
            .expect("retained payload");
        let error = write.commit().expect_err("uncharged payload must refuse");
        assert_eq!(error.class, "request-store-conflict");
        assert_eq!(opened.generation(), Ok(1));
    }

    /// ´test:unit:final-state-requires-its-pending-membership´
    #[test]
    fn final_state_requires_its_pending_membership() {
        let (_temp, opened, id, filed) = filed_fixture();
        let marked = current(&id, "marked", 1);
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        write
            .set_current(&id, Some(&filed), &marked)
            .expect("marked");
        write
            .append_history(&id, 1, &history(&"2".repeat(32), Some(0), &marked))
            .expect("history");
        let error = write
            .commit()
            .expect_err("missing pending membership refuses");
        assert_eq!(error.class, "request-store-conflict");
        assert_eq!(
            error.detail,
            format!("pending membership absent for final state: {id}")
        );
        assert_eq!(opened.generation(), Ok(1));
    }

    /// ´test:unit:prior-pending-membership-cannot-remain´
    #[test]
    fn prior_pending_membership_cannot_remain() {
        let (_temp, opened, id, filed) = filed_fixture();
        let marked = current(&id, "marked", 1);
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        write
            .set_current(&id, Some(&filed), &marked)
            .expect("marked");
        write
            .set_pending("permission-case", "marked", 1, &id, true)
            .expect("marked pending");
        write
            .append_history(&id, 1, &history(&"2".repeat(32), Some(0), &marked))
            .expect("history");
        let error = write
            .commit()
            .expect_err("prior pending membership refuses");
        assert_eq!(error.class, "request-store-conflict");
        assert_eq!(
            error.detail,
            format!("prior pending membership remains: {id}")
        );
        assert_eq!(opened.generation(), Ok(1));
    }

    /// ´test:unit:pending-insert-followed-by-state-change-refuses´
    #[test]
    fn pending_insert_followed_by_state_change_refuses() {
        let (_temp, opened, id, filed) = filed_fixture();
        let marked = current(&id, "marked", 1);
        let final_filed = current(&id, "filed", 1);
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        write
            .set_current(&id, Some(&filed), &marked)
            .expect("marked");
        write
            .set_pending("permission-case", "marked", 1, &id, true)
            .expect("marked pending");
        let current_key = Key::new(Table::Requests, vec![name(&id)]).expect("current key");
        let staged = write
            .checked_row(&current_key)
            .expect("checked staged current")
            .expect("staged current");
        write
            .set_current(&id, Some(&staged), &final_filed)
            .expect("filed again");
        write
            .append_history(&id, 1, &history(&"2".repeat(32), Some(0), &final_filed))
            .expect("history");
        let error = write
            .commit()
            .expect_err("mismatched pending membership refuses");
        assert_eq!(error.class, "request-store-conflict");
        assert_eq!(
            error.detail,
            format!("pending membership differs from final state: {id}")
        );
        assert_eq!(opened.generation(), Ok(1));
    }

    /// ´test:unit:tip-history-snapshot-must-equal-final-current´
    #[test]
    fn tip_history_snapshot_must_equal_final_current() {
        let (_temp, opened, id, filed) = filed_fixture();
        let marked = current(&id, "marked", 1);
        let other_snapshot = current(&id, "filed", 1);
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        write
            .set_current(&id, Some(&filed), &marked)
            .expect("marked");
        write
            .set_pending("permission-case", "filed", 1, &id, false)
            .expect("remove filed");
        write
            .set_pending("permission-case", "marked", 1, &id, true)
            .expect("add marked");
        write
            .append_history(&id, 1, &history(&"2".repeat(32), Some(0), &other_snapshot))
            .expect("mismatched history");
        let error = write
            .commit()
            .expect_err("proposed current differs from final tip");
        assert_eq!(error.class, "request-store-conflict");
        assert!(
            error
                .detail
                .contains("tip history differs from current request")
        );
        assert_eq!(opened.generation(), Ok(1));
    }

    /// ´test:unit:operation-outcome-must-remain-final-tip´
    #[test]
    fn operation_outcome_must_remain_final_tip() {
        let (_temp, opened, id, filed) = filed_fixture();
        let operation_id = "1".repeat(32);
        let outcome = json!({
            "input":{"command":"file","document":{}},"generation":2,
            "outcomes":[{"request_id":id,"ordinal":0}],"result":{}
        });
        let marked = current(&id, "marked", 1);
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        write
            .add_operation(&operation_id, &outcome, std::slice::from_ref(&id))
            .expect("outcome at current tip");
        write
            .set_current(&id, Some(&filed), &marked)
            .expect("advance");
        write
            .append_history(&id, 1, &history(&"2".repeat(32), Some(0), &marked))
            .expect("next history");
        write
            .set_pending("permission-case", "filed", 1, &id, false)
            .expect("remove filed");
        write
            .set_pending("permission-case", "marked", 1, &id, true)
            .expect("add marked");
        assert!(write.commit().is_err());
        assert_eq!(opened.generation(), Ok(1));
    }

    /// ´test:unit:addressed-request-memberships-follow-transitions´
    #[allow(clippy::too_many_lines)] // Three successive committed states share one checked fixture.
    #[test]
    fn addressed_request_memberships_follow_transitions() {
        let temp = tempfile::tempdir().expect("fixture root");
        fixture(temp.path());
        let root = File::open(temp.path()).expect("root descriptor");
        let opened = open(&root).expect("fixture open");
        let id = "0".repeat(64);
        let operation = "1".repeat(32);
        let mut filed = current(&id, "filed", 0);
        let body = json!({});
        let (filed_history, filed_charge) =
            super::super::open::tests::charged_initial(&mut filed, &body, &operation);
        let mut run = json!({"state":"live","custody":".launch-run","live":1,"pending":1,"corrections":0,"unpublished":0,"logical_bytes":filed_charge});
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        write
            .add_payload(&id, "body/0", &body)
            .expect("body payload");
        write.set_current(&id, None, &filed).expect("current");
        write
            .append_history(&id, 0, &filed_history)
            .expect("history");
        write
            .set_pending("permission-case", "filed", 1, &id, true)
            .expect("pending");
        write.add_run_member("run", &id).expect("run member");
        write.set_run("run", None, &run).expect("run summary");
        assert_eq!(write.adjust_live_count(1), Ok(1));
        assert_eq!(
            write.adjust_kind_count("permission-case", "filed", 1),
            Ok(1)
        );
        assert_eq!(write.commit(), Ok(1));

        let mut marked = current(&id, "marked", 1);
        let marked_charge = charged_transition(&filed, &mut marked, &operation);
        let mut marked_run = run.clone();
        marked_run["logical_bytes"] = json!(marked_charge);
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        write
            .set_current(&id, Some(&filed), &marked)
            .expect("current");
        write
            .append_history(&id, 1, &history(&operation, Some(0), &marked))
            .expect("history");
        write
            .set_pending("permission-case", "filed", 1, &id, false)
            .expect("remove old member");
        write
            .set_pending("permission-case", "marked", 1, &id, true)
            .expect("insert new member");
        assert_eq!(
            write.adjust_kind_count("permission-case", "filed", -1),
            Ok(0)
        );
        assert_eq!(
            write.adjust_kind_count("permission-case", "marked", 1),
            Ok(1)
        );
        write
            .set_run("run", Some(&run), &marked_run)
            .expect("updated run charge");
        assert_eq!(write.commit(), Ok(2));

        let mut decided = current(&id, "triage-decided", 2);
        let decided_charge = charged_transition(&marked, &mut decided, &operation);
        run = marked_run.clone();
        let mut decided_run = run.clone();
        decided_run["pending"] = json!(0);
        decided_run["logical_bytes"] = json!(decided_charge);
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        write
            .set_current(&id, Some(&marked), &decided)
            .expect("current");
        write
            .append_history(&id, 2, &history(&operation, Some(1), &decided))
            .expect("history");
        write
            .set_pending("permission-case", "marked", 1, &id, false)
            .expect("remove member");
        assert_eq!(
            write.adjust_kind_count("permission-case", "marked", -1),
            Ok(0)
        );
        assert_eq!(
            write.adjust_kind_count("permission-case", "triage-decided", 1),
            Ok(1)
        );
        write
            .set_run("run", Some(&run), &decided_run)
            .expect("final run charge");
        assert_eq!(write.commit(), Ok(3));

        let pending = Key::new(
            Table::Pending,
            vec![
                name("permission-case"),
                name("marked"),
                Field::Unsigned(1),
                name(&id),
            ],
        )
        .expect("pending key");
        let member = Key::new(Table::RunMembers, vec![name("run"), name(&id)]).expect("run key");
        let count = Key::new(
            Table::Policy,
            vec![
                name("counts"),
                name("permission-case"),
                name("triage-decided"),
            ],
        )
        .expect("count key");
        assert_eq!(opened.row(&pending, &FixtureDomains), Ok(None));
        assert_eq!(opened.row(&member, &FixtureDomains), Ok(Some(Value::Null)));
        assert_eq!(opened.row(&count, &FixtureDomains), Ok(Some(json!(1))));
        let capacity = Key::new(Table::Policy, vec![name("capacity"), name(""), name("")])
            .expect("capacity key");
        assert_eq!(
            opened
                .row(&capacity, &FixtureDomains)
                .expect("checked capacity")
                .expect("capacity row")["live"],
            1
        );
        assert_eq!(opened.generation(), Ok(3));
    }

    /// ´test:unit:operation-payloads-and-outcomes-commit-together´
    #[allow(clippy::too_many_lines)] // One batch and its distinct retry refusals share the committed fixture.
    #[test]
    fn operation_payloads_and_outcomes_commit_together() {
        let temp = tempfile::tempdir().expect("fixture root");
        fixture(temp.path());
        let root = File::open(temp.path()).expect("root descriptor");
        let opened = open(&root).expect("fixture open");
        let ids = [
            "0".repeat(64),
            "1".repeat(64),
            "2".repeat(64),
            "3".repeat(64),
        ];
        let operation_id = "3".repeat(32);
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        let mut run_charge = 0;
        for id in &ids {
            let mut current = current(id, "filed", 0);
            let body = json!({"source":"fixture"});
            let (event, charge) =
                super::super::open::tests::charged_initial(&mut current, &body, &operation_id);
            run_charge += charge;
            write.add_payload(id, "body/0", &body).expect("payload");
            write.set_current(id, None, &current).expect("current");
            write.append_history(id, 0, &event).expect("history");
            write
                .set_pending("permission-case", "filed", 1, id, true)
                .expect("pending");
            write.add_run_member("run", id).expect("run member");
        }
        write
            .set_run("run", None, &json!({"state":"live","custody":".launch-run","live":4,"pending":4,"corrections":0,"unpublished":0,"logical_bytes":run_charge}))
            .expect("run charge");
        assert_eq!(
            write.adjust_kind_count("permission-case", "filed", 4),
            Ok(4)
        );
        let outcome = json!({
            "input":{"command":"file","document":{}},"generation":1,
            "outcomes":[
                {"request_id":ids[1],"ordinal":0},
                {"request_id":ids[0],"ordinal":0},
                {"request_id":ids[2],"ordinal":0},
                {"request_id":ids[3],"ordinal":0}
            ],
            "result":{}
        });
        write
            .add_operation(&operation_id, &outcome, &[ids[1].clone(), ids[0].clone()])
            .expect("ordered operation");
        assert_eq!(
            write
                .request(&ids[0])
                .expect("uncommitted request")
                .expect("current")
                .body,
            json!({"source":"fixture"})
        );
        assert!(write.replay(&operation_id, &outcome["input"]).is_err());
        assert_eq!(write.commit(), Ok(1));
        let write = opened
            .begin_mutation(&FixtureDomains)
            .expect("checked read lock");
        assert_eq!(
            write
                .request(&ids[0])
                .expect("transaction request")
                .expect("current")
                .body,
            json!({"source":"fixture"})
        );
        assert_eq!(
            write.replay(&operation_id, &outcome["input"]),
            Ok(Some(outcome.clone()))
        );
        let different_input = json!({"command":"file","document":{"other":true}});
        assert!(write.replay(&operation_id, &different_input).is_err());
        drop(write);
        let key = Key::new(Table::Operations, vec![name(&operation_id)]).expect("operation key");
        assert_eq!(opened.row(&key, &FixtureDomains), Ok(Some(outcome.clone())));
        for id in &ids {
            let payload =
                Key::new(Table::Payloads, vec![name(id), name("body/0")]).expect("payload key");
            assert_eq!(
                opened.row(&payload, &FixtureDomains),
                Ok(Some(json!({"source":"fixture"})))
            );
        }

        let mut wrong_order = outcome.clone();
        wrong_order["generation"] = json!(2);
        wrong_order["outcomes"]
            .as_array_mut()
            .expect("outcomes")
            .swap(0, 1);
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        assert!(
            write
                .add_operation(
                    &"4".repeat(32),
                    &wrong_order,
                    &[ids[1].clone(), ids[0].clone()]
                )
                .is_err()
        );
        assert!(write.commit().is_err());
        assert_eq!(opened.generation(), Ok(1));

        let mut wrong_unnamed = outcome.clone();
        wrong_unnamed["generation"] = json!(2);
        wrong_unnamed["outcomes"]
            .as_array_mut()
            .expect("outcomes")
            .swap(2, 3);
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        assert!(
            write
                .add_operation(
                    &"8".repeat(32),
                    &wrong_unnamed,
                    &[ids[1].clone(), ids[0].clone()]
                )
                .is_err()
        );
        assert!(write.commit().is_err());

        let mut reused = outcome.clone();
        reused["generation"] = json!(2);
        reused["input"]["command"] = json!("different-command");
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        assert!(
            write
                .add_operation(&operation_id, &reused, &[ids[1].clone(), ids[0].clone()])
                .is_err()
        );
        assert!(write.commit().is_err());
        assert_eq!(opened.generation(), Ok(1));

        let mut duplicate = reused.clone();
        duplicate["outcomes"][2]["request_id"] = json!(ids[0]);
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        assert!(
            write
                .add_operation(
                    &"5".repeat(32),
                    &duplicate,
                    &[ids[1].clone(), ids[0].clone()]
                )
                .is_err()
        );
        assert!(write.commit().is_err());

        let mut missing = reused.clone();
        missing["outcomes"]
            .as_array_mut()
            .expect("outcomes")
            .remove(1);
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        assert!(
            write
                .add_operation(&"6".repeat(32), &missing, &[ids[1].clone(), ids[0].clone()])
                .is_err()
        );
        assert!(write.commit().is_err());
        let mut wrong_tip = reused;
        wrong_tip["outcomes"][0]["ordinal"] = json!(1);
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        assert!(
            write
                .add_operation(
                    &"7".repeat(32),
                    &wrong_tip,
                    &[ids[1].clone(), ids[0].clone()]
                )
                .is_err()
        );
        assert!(write.commit().is_err());
        drop(opened);
        let reopened = open(&root).expect("reopen committed operation");
        assert_eq!(reopened.row(&key, &FixtureDomains), Ok(Some(outcome)));
        for id in &ids {
            let current = Key::new(Table::Requests, vec![name(id)]).expect("current key");
            let payload =
                Key::new(Table::Payloads, vec![name(id), name("body/0")]).expect("payload key");
            assert!(
                reopened
                    .row(&current, &FixtureDomains)
                    .expect("checked current")
                    .is_some()
            );
            assert!(
                reopened
                    .row(&payload, &FixtureDomains)
                    .expect("checked payload")
                    .is_some()
            );
        }
    }

    /// ´test:unit:door-aliases-share-one-checked-namespace´
    #[test]
    fn door_aliases_share_one_checked_namespace() {
        let temp = tempfile::tempdir().expect("fixture root");
        fixture(temp.path());
        let root = File::open(temp.path()).expect("root descriptor");
        let opened = open(&root).expect("fixture open");
        let ids = ["0".repeat(64), "1".repeat(64)];
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        let mut run_charge = 0;
        for (id, kind) in ids.iter().zip(["door-before-effect", "door-after-effect"]) {
            let mut value = current(id, "filed", 0);
            value["kind"] = json!(kind);
            let body = json!({});
            let (event, charge) =
                super::super::open::tests::charged_initial(&mut value, &body, &"2".repeat(32));
            run_charge += charge;
            write
                .add_payload(id, "body/0", &body)
                .expect("door payload");
            write.set_current(id, None, &value).expect("door request");
            write.append_history(id, 0, &event).expect("door history");
            write
                .set_pending(kind, "filed", 1, id, true)
                .expect("door pending");
            write.add_run_member("run", id).expect("run member");
            assert_eq!(write.adjust_kind_count(kind, "filed", 1), Ok(1));
        }
        write
            .set_run("run", None, &json!({"state":"live","custody":".launch-run","live":2,"pending":2,"corrections":0,"unpublished":0,"logical_bytes":run_charge}))
            .expect("run charge");
        write
            .add_alias("run", "run:first", &ids[0])
            .expect("first alias");
        write
            .add_alias("run", "run:second", &ids[1])
            .expect("second alias");
        assert_eq!(write.commit(), Ok(1));
        for (legacy, id) in [("run:first", &ids[0]), ("run:second", &ids[1])] {
            let key = Key::new(
                Table::IdentityAliases,
                vec![name("door"), name("run"), name(legacy)],
            )
            .expect("door alias key");
            assert_eq!(
                opened.row(&key, &FixtureDomains),
                Ok(Some(json!({"request_id":id})))
            );
        }
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        assert!(write.add_alias("run", "run:first", &ids[1]).is_err());
        assert!(write.commit().is_err());
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        assert!(write.add_alias("run", "other:first", &ids[0]).is_err());
        assert!(write.commit().is_err());
        assert!(
            Key::new(
                Table::IdentityAliases,
                vec![name("permission"), name("run"), name("run:first")]
            )
            .is_err()
        );
    }

    fn reviewed_fixture_at(
        review_at: u64,
    ) -> (
        tempfile::TempDir,
        super::super::Opened,
        String,
        Value,
        Value,
    ) {
        let temp = tempfile::tempdir().expect("fixture root");
        fixture(temp.path());
        let root = File::open(temp.path()).expect("root descriptor");
        let opened = open(&root).expect("fixture open");
        let id = "0".repeat(64);
        let review = crate::review::next(&id, review_at, &[]).expect("valid review");
        let mut marked = current(&id, "marked", 0);
        marked["review"] = serde_json::to_value(&review).expect("review value");
        let operation = "1".repeat(32);
        let body = json!({});
        let (event, charge) =
            super::super::open::tests::charged_initial(&mut marked, &body, &operation);
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        write.add_payload(&id, "body/0", &body).expect("payload");
        write
            .set_current(&id, None, &marked)
            .expect("reviewed current");
        write
            .append_history(&id, 0, &event)
            .expect("first review history");
        write
            .set_pending("permission-case", "marked", 1, &id, true)
            .expect("review pending");
        write.add_run_member("run", &id).expect("run member");
        write
            .add_review_id(&id, &review.review_id, 0)
            .expect("review identity");
        let run = json!({"state":"live","custody":".launch-run","live":1,"pending":1,"corrections":0,"unpublished":0,"logical_bytes":charge});
        write.set_run("run", None, &run).expect("run charge");
        assert_eq!(
            write.adjust_kind_count("permission-case", "marked", 1),
            Ok(1)
        );
        assert_eq!(write.commit(), Ok(1));
        (temp, opened, id, marked, run)
    }

    fn reviewed_fixture() -> (
        tempfile::TempDir,
        super::super::Opened,
        String,
        Value,
        Value,
    ) {
        reviewed_fixture_at(100)
    }

    /// ´test:unit:new-review-commits-with-first-identity´
    #[test]
    fn new_review_commits_with_first_identity() {
        let (_temp, opened, id, marked, _) = reviewed_fixture();
        let review_id = marked["review"]["review_id"]
            .as_str()
            .expect("review identity");
        let key = Key::new(Table::ReviewIds, vec![name(&id), name(review_id)]).expect("review key");
        assert_eq!(
            opened.row(&key, &FixtureDomains),
            Ok(Some(json!({"ordinal":0})))
        );
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        assert!(write.add_review_id(&id, review_id, 0).is_err());
        assert!(write.commit().is_err());
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        assert!(write.add_review_id(&id, "ffffffff", 1).is_err());
        assert!(write.commit().is_err());
        assert_eq!(
            opened.row(&key, &FixtureDomains),
            Ok(Some(json!({"ordinal":0})))
        );
    }

    /// ´test:unit:missing-wrong-or-reused-review-identity-aborts-batch´
    #[test]
    fn missing_wrong_or_reused_review_identity_aborts_batch() {
        let (_temp, opened, id, filed) = filed_fixture();
        let review = crate::review::next(&id, 100, &[]).expect("new review");
        let mut marked = current(&id, "marked", 1);
        marked["review"] = serde_json::to_value(&review).expect("review value");
        let attempt_key = Key::new(
            Table::Policy,
            vec![name("attempt"), name("incomplete"), name("")],
        )
        .expect("preceding member key");
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        write
            .set_attempt("incomplete", &Value::Null, &json!({"phase":"incomplete","run":"run","reason":"repair","rollback":"not-required","at_unix_ns":1}))
            .expect("valid preceding member");
        write
            .set_current(&id, Some(&filed), &marked)
            .expect("reviewed current");
        write
            .append_history(&id, 1, &history(&"2".repeat(32), Some(0), &marked))
            .expect("first review event");
        let error = write.commit().expect_err("omitted identity refuses batch");
        assert_eq!(error.class, "request-store-conflict");
        assert_eq!(
            error.detail,
            format!("review identity binding absent: {id}")
        );
        assert_eq!(
            opened.row(&attempt_key, &FixtureDomains),
            Ok(Some(Value::Null))
        );
        assert_eq!(opened.generation(), Ok(1));

        let mut carried = marked.clone();
        carried["history_tip"] = json!(2);
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        write
            .set_current(&id, Some(&filed), &marked)
            .expect("first reviewed current");
        write
            .append_history(&id, 1, &history(&"2".repeat(32), Some(0), &marked))
            .expect("first review event");
        let current_key = Key::new(Table::Requests, vec![name(&id)]).expect("current key");
        let staged = write
            .checked_row(&current_key)
            .expect("checked staged current")
            .expect("staged current");
        write
            .set_current(&id, Some(&staged), &carried)
            .expect("carried current");
        write
            .append_history(&id, 2, &history(&"3".repeat(32), Some(1), &carried))
            .expect("carried review event");
        write
            .add_review_id(&id, &review.review_id, 2)
            .expect("later event matches review");
        let error = write.commit().expect_err("wrong first ordinal refuses");
        assert_eq!(error.class, "request-store-conflict");
        assert_eq!(
            error.detail,
            format!("review identity binding differs: {id}")
        );
        assert_eq!(opened.generation(), Ok(1));

        let (_temp, opened, id, marked, _) = reviewed_fixture();
        let review_id = marked["review"]["review_id"]
            .as_str()
            .expect("review identity");
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        assert!(write.add_review_id(&id, review_id, 0).is_err());
        assert!(write.commit().is_err());
        assert_eq!(opened.generation(), Ok(1));

        // These distinct valid instants collide in the eight-digit review identifier.
        let (_temp, opened, id, first, _) = reviewed_fixture_at(4_339);
        let changed_review = crate::review::next(&id, 126_641, &[]).expect("colliding review");
        assert_eq!(first["review"]["review_id"], changed_review.review_id);
        let mut changed = first.clone();
        changed["history_tip"] = json!(1);
        changed["review"] = serde_json::to_value(changed_review).expect("review value");
        charged_transition(&first, &mut changed, &"4".repeat(32));
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        write
            .set_current(&id, Some(&first), &changed)
            .expect("changed review current");
        write
            .append_history(&id, 1, &history(&"4".repeat(32), Some(0), &changed))
            .expect("changed review event");
        let error = write
            .commit()
            .expect_err("same identity changed value refuses");
        assert_eq!(error.class, "request-store-conflict");
        assert_eq!(
            error.detail,
            format!("review value changed under identity: {id}")
        );
        assert_eq!(opened.generation(), Ok(1));
    }

    /// ´test:unit:carried-review-needs-no-new-identity´
    #[test]
    fn carried_review_needs_no_new_identity() {
        let (_temp, opened, id, marked, run) = reviewed_fixture();
        let mut decided = current(&id, "triage-decided", 1);
        decided["review"] = marked["review"].clone();
        let charge = charged_transition(&marked, &mut decided, &"2".repeat(32));
        let mut next_run = run.clone();
        next_run["pending"] = json!(0);
        next_run["logical_bytes"] = json!(charge);
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        write
            .set_current(&id, Some(&marked), &decided)
            .expect("decided current");
        write
            .append_history(&id, 1, &history(&"2".repeat(32), Some(0), &decided))
            .expect("carried review event");
        write
            .set_pending("permission-case", "marked", 1, &id, false)
            .expect("remove pending member");
        write
            .adjust_kind_count("permission-case", "marked", -1)
            .expect("marked count");
        write
            .adjust_kind_count("permission-case", "triage-decided", 1)
            .expect("decided count");
        write
            .set_run("run", Some(&run), &next_run)
            .expect("run charge");
        assert_eq!(write.commit(), Ok(2));
        let key = Key::new(Table::Requests, vec![name(&id)]).expect("request key");
        assert_eq!(opened.row(&key, &FixtureDomains), Ok(Some(decided)));
    }

    /// ´test:unit:intermediate-review-clear-refuses-even-after-later-review´
    #[test]
    fn intermediate_review_clear_refuses_even_after_later_review() {
        let (_temp, opened, id, filed) = filed_fixture();
        let review = crate::review::next(&id, 100, &[]).expect("first review");
        let mut first = current(&id, "marked", 1);
        first["review"] = serde_json::to_value(&review).expect("first review value");
        charged_transition(&filed, &mut first, &"2".repeat(32));
        let mut second = first.clone();
        second["history_tip"] = json!(2);
        second["review"] = Value::Null;
        charged_transition(&first, &mut second, &"3".repeat(32));
        let next_review = crate::review::next(&id, 200, &[review]).expect("later review");
        let mut third = second.clone();
        third["history_tip"] = json!(3);
        third["review"] = serde_json::to_value(&next_review).expect("later review value");
        charged_transition(&second, &mut third, &"4".repeat(32));
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        write
            .set_current(&id, Some(&filed), &first)
            .expect("first current");
        write
            .append_history(&id, 1, &history(&"2".repeat(32), Some(0), &first))
            .expect("first event");
        write
            .add_review_id(
                &id,
                first["review"]["review_id"].as_str().expect("first id"),
                1,
            )
            .expect("first identity");
        write
            .set_current(&id, Some(&first), &second)
            .expect("cleared current");
        write
            .append_history(&id, 2, &history(&"3".repeat(32), Some(1), &second))
            .expect("clearing event");
        write
            .set_current(&id, Some(&second), &third)
            .expect("later current");
        write
            .append_history(&id, 3, &history(&"4".repeat(32), Some(2), &third))
            .expect("later event");
        write
            .add_review_id(
                &id,
                third["review"]["review_id"].as_str().expect("later id"),
                3,
            )
            .expect("later identity");
        let error = write.commit().expect_err("intermediate clear refuses");
        assert_eq!(error.class, "request-store-conflict");
        assert_eq!(error.detail, format!("review cleared: {id}"));
        assert_eq!(opened.generation(), Ok(1));
    }

    /// ´test:unit:intermediate-review-reuse-refuses-whole-batch´
    #[test]
    fn intermediate_review_reuse_refuses_whole_batch() {
        let (_temp, opened, id, filed) = filed_fixture();
        let first_review = crate::review::next(&id, 100, &[]).expect("first review");
        let later_review = crate::review::next(&id, 200, std::slice::from_ref(&first_review))
            .expect("later review");
        let mut first = current(&id, "marked", 1);
        first["review"] = serde_json::to_value(&first_review).expect("first review value");
        charged_transition(&filed, &mut first, &"2".repeat(32));
        let mut second = first.clone();
        second["history_tip"] = json!(2);
        second["review"] = serde_json::to_value(&later_review).expect("later review value");
        charged_transition(&first, &mut second, &"3".repeat(32));
        let mut third = second.clone();
        third["history_tip"] = json!(3);
        third["review"] = first["review"].clone();
        charged_transition(&second, &mut third, &"4".repeat(32));
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        write
            .set_current(&id, Some(&filed), &first)
            .expect("first current");
        write
            .append_history(&id, 1, &history(&"2".repeat(32), Some(0), &first))
            .expect("first event");
        write
            .add_review_id(&id, &first_review.review_id, 1)
            .expect("first identity");
        write
            .set_current(&id, Some(&first), &second)
            .expect("later current");
        write
            .append_history(&id, 2, &history(&"3".repeat(32), Some(1), &second))
            .expect("later event");
        write
            .add_review_id(&id, &later_review.review_id, 2)
            .expect("later identity");
        write
            .set_current(&id, Some(&second), &third)
            .expect("reused current");
        write
            .append_history(&id, 3, &history(&"4".repeat(32), Some(2), &third))
            .expect("reused event");
        let error = write.commit().expect_err("reused review refuses batch");
        assert_eq!(error.class, "request-store-conflict");
        assert_eq!(
            error.detail,
            format!("review instant did not advance: {id}")
        );
        assert_eq!(opened.generation(), Ok(1));
    }

    /// ´test:unit:review-clear-refuses-but-reviewless-mark-before-first-review-commits´
    #[test]
    fn review_clear_refuses_but_reviewless_mark_before_first_review_commits() {
        let (_temp, opened, id, marked, _) = reviewed_fixture();
        let mut cleared = marked.clone();
        cleared["history_tip"] = json!(1);
        cleared["review"] = Value::Null;
        charged_transition(&marked, &mut cleared, &"2".repeat(32));
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        write
            .set_current(&id, Some(&marked), &cleared)
            .expect("cleared current");
        write
            .append_history(&id, 1, &history(&"2".repeat(32), Some(0), &cleared))
            .expect("clearing event");
        let error = write.commit().expect_err("committed review cannot clear");
        assert_eq!(error.class, "request-store-conflict");
        assert_eq!(error.detail, format!("review cleared: {id}"));
        assert_eq!(opened.generation(), Ok(1));

        let (_temp, opened, id, filed) = filed_fixture();
        let mut reviewless = current(&id, "marked", 1);
        let charge = charged_transition(&filed, &mut reviewless, &"2".repeat(32));
        let prior_run = json!({"state":"live","custody":".launch-run","live":1,"pending":1,"corrections":0,"unpublished":0,"logical_bytes":filed["logical_bytes"]});
        let next_run = json!({"state":"live","custody":".launch-run","live":1,"pending":1,"corrections":0,"unpublished":0,"logical_bytes":charge});
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        write
            .set_current(&id, Some(&filed), &reviewless)
            .expect("reviewless marked current");
        write
            .append_history(&id, 1, &history(&"2".repeat(32), Some(0), &reviewless))
            .expect("reviewless marked event");
        write
            .set_pending("permission-case", "filed", 1, &id, false)
            .expect("remove filed pending");
        write
            .set_pending("permission-case", "marked", 1, &id, true)
            .expect("add marked pending");
        write
            .adjust_kind_count("permission-case", "filed", -1)
            .expect("filed count");
        write
            .adjust_kind_count("permission-case", "marked", 1)
            .expect("marked count");
        write
            .set_run("run", Some(&prior_run), &next_run)
            .expect("run charge");
        assert_eq!(write.commit(), Ok(2));
        let key = Key::new(Table::Requests, vec![name(&id)]).expect("request key");
        assert_eq!(opened.row(&key, &FixtureDomains), Ok(Some(reviewless)));
    }

    /// ´test:unit:review-agreement-reads-only-affected-keys´
    #[test]
    fn review_agreement_reads_only_affected_keys() {
        let (_temp, opened, id, marked, run) = reviewed_fixture();
        let unrelated = "a".repeat(64);
        let mut retained = current(&unrelated, "filed", 0);
        retained["run"] = json!("other-run");
        let (retained_event, retained_charge) =
            super::super::open::tests::charged_initial(&mut retained, &json!({}), &"a".repeat(32));
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        write
            .add_payload(&unrelated, "body/0", &json!({}))
            .expect("unrelated body");
        write
            .set_current(&unrelated, None, &retained)
            .expect("unrelated current");
        write
            .append_history(&unrelated, 0, &retained_event)
            .expect("unrelated history");
        write
            .set_pending("permission-case", "filed", 1, &unrelated, true)
            .expect("unrelated pending");
        write
            .add_run_member("other-run", &unrelated)
            .expect("unrelated member");
        write.set_run(
            "other-run",
            None,
            &json!({"state":"live","custody":".launch-other-run","live":1,"pending":1,"corrections":0,"unpublished":0,"logical_bytes":retained_charge}),
        ).expect("unrelated run");
        write.adjust_live_count(1).expect("unrelated live count");
        write
            .adjust_kind_count("permission-case", "filed", 1)
            .expect("unrelated kind count");
        assert_eq!(write.commit(), Ok(2));

        let mut decided = current(&id, "triage-decided", 1);
        decided["review"] = marked["review"].clone();
        let charge = charged_transition(&marked, &mut decided, &"2".repeat(32));
        let mut next_run = run.clone();
        next_run["pending"] = json!(0);
        next_run["logical_bytes"] = json!(charge);
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        write
            .set_current(&id, Some(&marked), &decided)
            .expect("decided current");
        write
            .append_history(&id, 1, &history(&"2".repeat(32), Some(0), &decided))
            .expect("decided event");
        write
            .set_pending("permission-case", "marked", 1, &id, false)
            .expect("remove pending member");
        write
            .adjust_kind_count("permission-case", "marked", -1)
            .expect("marked count");
        write
            .adjust_kind_count("permission-case", "triage-decided", 1)
            .expect("decided count");
        write
            .set_run("run", Some(&run), &next_run)
            .expect("run charge");
        let mut accessed = Vec::new();
        assert_eq!(
            write.check_review_identities_with(|key| {
                accessed.push(key.clone());
                write.row(key)
            }),
            Ok(())
        );
        assert!(accessed.iter().any(|key| key.table() == Table::History));
        assert!(accessed.iter().any(|key| key.table() == Table::ReviewIds));
        assert!(accessed.iter().any(|key| key.table() == Table::Requests));
        assert!(
            accessed
                .iter()
                .all(|key| { !key.fields.iter().any(|field| field == &name(&unrelated)) })
        );
        drop(write.take_accessed_keys());
        write.prepare_totals().expect("affected charge preparation");
        let charge_reads = write.take_accessed_keys();
        assert!(
            charge_reads
                .iter()
                .any(|key| key.table() == Table::Requests)
        );
        assert!(charge_reads.iter().all(|key| key.table() != Table::History));
        assert!(
            charge_reads
                .iter()
                .all(|key| !key.fields.iter().any(|field| field == &name(&unrelated)))
        );
        assert_eq!(write.commit(), Ok(3));
    }

    /// ´test:unit:mutation-trace-covers-named-writes-and-commit´
    #[test]
    fn mutation_trace_covers_named_writes_and_commit() {
        let (_temp, opened, id, mut prior) = filed_fixture();
        let current_key = Key::new(Table::Requests, vec![name(&id)]).expect("current key");
        for ordinal in 1..=2 {
            let next = current(&id, "filed", ordinal);
            let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
            write
                .set_current(&id, Some(&prior), &next)
                .expect("next current");
            write
                .append_history(
                    &id,
                    ordinal,
                    &history(&ordinal.to_string().repeat(32), Some(ordinal - 1), &next),
                )
                .expect("next history");
            write.commit().expect("retained event");
            prior = opened
                .row(&current_key, &FixtureDomains)
                .expect("checked current")
                .expect("retained current");
        }

        let unrelated = "a".repeat(64);
        let mut retained = current(&unrelated, "filed", 0);
        retained["run"] = json!("other-run");
        let (retained_event, retained_charge) =
            super::super::open::tests::charged_initial(&mut retained, &json!({}), &"a".repeat(32));
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        write
            .add_payload(&unrelated, "body/0", &json!({}))
            .expect("unrelated payload");
        write
            .set_current(&unrelated, None, &retained)
            .expect("unrelated current");
        write
            .append_history(&unrelated, 0, &retained_event)
            .expect("unrelated history");
        write
            .set_pending("permission-case", "filed", 1, &unrelated, true)
            .expect("unrelated pending");
        write
            .add_run_member("other-run", &unrelated)
            .expect("unrelated member");
        write
            .set_run(
                "other-run",
                None,
                &json!({"state":"live","custody":".launch-other-run","live":1,"pending":1,"corrections":0,"unpublished":0,"logical_bytes":retained_charge}),
            )
            .expect("unrelated run");
        write
            .adjust_kind_count("permission-case", "filed", 1)
            .expect("unrelated count");
        write.commit().expect("unrelated retained history");

        let next = current(&id, "filed", 3);
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        let trace = write.accessed_keys_after_commit();
        write
            .set_current(&id, Some(&prior), &next)
            .expect("affected current");
        write
            .append_history(&id, 3, &history(&"4".repeat(32), Some(2), &next))
            .expect("affected event");
        let predecessor =
            Key::new(Table::History, vec![name(&id), Field::Unsigned(2)]).expect("predecessor");
        assert!(trace.borrow().contains(&current_key));
        assert!(trace.borrow().contains(&predecessor));
        write.prepare_totals().expect("prepared totals");
        write.commit().expect("affected commit");
        let accessed = trace.borrow();
        let final_event =
            Key::new(Table::History, vec![name(&id), Field::Unsigned(3)]).expect("final event");
        assert!(accessed.contains(&final_event));
        assert!(accessed.contains(&predecessor));
        assert!(
            accessed
                .iter()
                .all(|key| !key.fields.iter().any(|field| field == &name(&unrelated)))
        );
        assert!(
            accessed
                .iter()
                .filter(|key| key.table() == Table::History)
                .all(|key| !matches!(key.fields.get(1), Some(Field::Unsigned(0 | 1))))
        );
    }

    fn alter_committed_tip(opened: &super::super::Opened, id: &str, filed: &Value) {
        let key = Key::new(Table::History, vec![name(id), Field::Unsigned(0)])
            .expect("committed history key");
        let mut changed_event = history(&"1".repeat(32), None, filed);
        changed_event["current"]["worker"] = json!("warker");
        let bytes = envelope(opened.identity(), &key, &changed_event, &FixtureDomains)
            .expect("schema-valid altered event");
        let mut raw = opened.database.begin_write().expect("raw fixture write");
        raw.set_durability(redb::Durability::Immediate)
            .expect("fixture durability");
        let mut table = raw
            .open_table(redb::TableDefinition::<&[u8], &[u8]>::new("history"))
            .expect("history table");
        table
            .insert(key.encode().as_slice(), bytes.as_slice())
            .expect("replace with checked but inconsistent snapshot");
        drop(table);
        raw.commit().expect("fixture alteration");
    }

    /// ´test:unit:review-baseline-must-match-committed-current´
    #[test]
    fn review_baseline_must_match_committed_current() {
        let (_temp, opened, id, filed) = filed_fixture();
        alter_committed_tip(&opened, &id, &filed);

        let mut marked = current(&id, "marked", 1);
        charged_transition(&filed, &mut marked, &"2".repeat(32));
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        write
            .set_current(&id, Some(&filed), &marked)
            .expect("marked current");
        write
            .append_history(&id, 1, &history(&"2".repeat(32), Some(0), &marked))
            .expect("new history");
        let error = write.commit().expect_err("committed baseline differs");
        assert_eq!(error.class, "request-store-integrity");
        let current_key = Key::new(Table::Requests, vec![name(&id)]).expect("current key");
        let expected = format!(
            "requests: review baseline differs from committed current request: {}",
            super::super::key_handle(&current_key.encode())
        );
        assert_eq!(error.detail, expected);
        assert!(!error.detail.contains(&id));
        assert_eq!(opened.generation(), Ok(1));
    }

    /// ´test:unit:committed-tip-absence-has-history-handle´
    #[test]
    fn committed_tip_absence_has_history_handle() {
        let (_temp, opened, id, filed) = filed_fixture();
        let mut marked = current(&id, "marked", 1);
        charged_transition(&filed, &mut marked, &"2".repeat(32));
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        write
            .set_current(&id, Some(&filed), &marked)
            .expect("marked current");
        write
            .append_history(&id, 1, &history(&"2".repeat(32), Some(0), &marked))
            .expect("next event");
        let committed_key =
            Key::new(Table::History, vec![name(&id), Field::Unsigned(0)]).expect("tip key");
        let error = write
            .check_review_identities_with(|key| {
                if key == &committed_key {
                    Ok(None)
                } else {
                    write.row(key)
                }
            })
            .expect_err("missing committed tip refuses at baseline read");
        assert_eq!(error.class, "request-store-integrity");
        assert_eq!(
            error.detail,
            format!(
                "history: review baseline history absent: {}",
                super::super::key_handle(&committed_key.encode())
            )
        );
        assert!(!error.detail.contains(&id));
        drop(write);
        assert_eq!(opened.generation(), Ok(1));
    }

    /// ´test:unit:unchanged-current-tip-fault-is-stored-integrity´
    #[test]
    fn unchanged_current_tip_fault_is_stored_integrity() {
        for touch in ["membership", "payload", "restored current"] {
            let (_temp, opened, id, filed) = filed_fixture();
            alter_committed_tip(&opened, &id, &filed);
            let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
            match touch {
                "membership" => write
                    .set_pending("permission-case", "filed", 1, &id, false)
                    .expect("membership touch"),
                "payload" => write
                    .add_payload(&id, "body/1", &json!({}))
                    .expect("payload touch"),
                _ => {
                    let marked = current(&id, "marked", 0);
                    write
                        .set_current(&id, Some(&filed), &marked)
                        .expect("changed current");
                    let key = Key::new(Table::Requests, vec![name(&id)]).expect("current key");
                    let staged = write
                        .checked_row(&key)
                        .expect("staged read")
                        .expect("current");
                    write
                        .set_current(&id, Some(&staged), &filed)
                        .expect("restored current");
                }
            }
            let error = write.commit().expect_err("stored mismatch refuses");
            let key = Key::new(Table::Requests, vec![name(&id)]).expect("current key");
            assert_eq!(error.class, "request-store-integrity", "{touch}");
            assert_eq!(
                error.detail,
                format!(
                    "requests: tip history differs from current request: {}",
                    super::super::key_handle(&key.encode())
                ),
                "{touch}"
            );
            assert!(!error.detail.contains(&id), "{touch}");
            assert_eq!(opened.generation(), Ok(1), "{touch}");
        }
    }

    /// ´test:unit:unchanged-current-missing-tip-is-stored-integrity´
    #[test]
    fn unchanged_current_missing_tip_is_stored_integrity() {
        let (_temp, opened, id, _filed) = filed_fixture();
        let history_key =
            Key::new(Table::History, vec![name(&id), Field::Unsigned(0)]).expect("tip key");
        let mut raw = opened.database.begin_write().expect("raw fixture write");
        raw.set_durability(redb::Durability::Immediate)
            .expect("fixture durability");
        let mut table = raw
            .open_table(redb::TableDefinition::<&[u8], &[u8]>::new("history"))
            .expect("history table");
        table
            .remove(history_key.encode().as_slice())
            .expect("remove committed tip");
        drop(table);
        raw.commit().expect("fixture alteration");

        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        write
            .set_pending("permission-case", "filed", 1, &id, false)
            .expect("membership touch");
        let error = write.commit().expect_err("committed tip absence refuses");
        assert_eq!(error.class, "request-store-integrity");
        assert_eq!(
            error.detail,
            format!(
                "history: current tip history absent: {}",
                super::super::key_handle(&history_key.encode())
            )
        );
        assert!(!error.detail.contains(&id));
        assert_eq!(opened.generation(), Ok(1));
    }

    /// ´test:unit:proposed-current-missing-tip-is-conflict´
    #[test]
    fn proposed_current_missing_tip_is_conflict() {
        let (_temp, opened, id, filed) = filed_fixture();
        let marked = current(&id, "marked", 1);
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        write
            .set_current(&id, Some(&filed), &marked)
            .expect("proposed current");
        let error = write.commit().expect_err("proposed tip entry absent");
        assert_eq!(error.class, "request-store-conflict");
        assert!(error.detail.contains("current tip history absent"));
        assert_eq!(opened.generation(), Ok(1));
    }

    /// ´test:unit:mode-ledger-and-memberless-run-are-addressed´
    #[allow(clippy::too_many_lines)] // Mode rows, lifecycle creation, and custody refusal share the same initial store.
    #[test]
    fn mode_ledger_and_memberless_run_are_addressed() {
        let temp = tempfile::tempdir().expect("fixture root");
        fixture(temp.path());
        let root = File::open(temp.path()).expect("root descriptor");
        let opened = open(&root).expect("fixture open");
        let empty = json!({"settings":[]});
        let loop_mode = json!({"settings":[{"name":"loop"}]});
        let class_a = json!({"settings":[{"name":"a"}]});
        let class_b = json!({"settings":[{"name":"b"},{"name":"c"}]});
        let run = json!({"state":"live","custody":".launch-run","live":0,"pending":0,"corrections":0,"unpublished":0,"logical_bytes":0});
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        let empty_class = json!({"live":0,"corrections":0,"unpublished":0,"logical_bytes":0});
        write
            .set_class_summary("a", None, &empty_class)
            .expect("first class summary");
        write
            .set_class_summary("b", None, &empty_class)
            .expect("second class summary");
        write
            .set_mode(None, Some(&empty), &loop_mode)
            .expect("loop mode");
        write
            .set_mode(Some("a"), None, &class_a)
            .expect("first class mode");
        write
            .set_mode(Some("b"), None, &class_b)
            .expect("second class mode");
        write.set_run("run", None, &run).expect("memberless run");
        assert_eq!(write.commit(), Ok(1));
        let modes = [("loop", "", 1), ("class", "a", 1), ("class", "b", 2)];
        let ledger_revision: usize = modes
            .iter()
            .map(|(family, detail, expected)| {
                let key = Key::new(
                    Table::Policy,
                    vec![name("mode"), name(family), name(detail)],
                )
                .expect("mode key");
                let value = opened
                    .row(&key, &FixtureDomains)
                    .expect("checked mode")
                    .expect("mode row");
                let length = value["settings"].as_array().expect("settings").len();
                assert_eq!(length, *expected);
                length
            })
            .sum();
        assert_eq!(ledger_revision, 4);
        let run_key = Key::new(Table::Runs, vec![name("run")]).expect("run key");
        assert_eq!(opened.row(&run_key, &FixtureDomains), Ok(Some(run)));
        for custody in ["/absolute", "nested/child"] {
            let invalid = json!({"state":"live","custody":custody,"live":0,"pending":0,"corrections":0,"unpublished":0,"logical_bytes":0});
            let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
            assert!(write.set_run("run", Some(&json!({"state":"live","custody":".launch-run","live":0,"pending":0,"corrections":0,"unpublished":0,"logical_bytes":0})), &invalid).is_err());
            assert!(write.commit().is_err());
        }
    }

    /// ´test:unit:last-index-refusal-aborts-entire-batch´
    #[test]
    fn last_index_refusal_aborts_entire_batch() {
        let temp = tempfile::tempdir().expect("fixture root");
        fixture(temp.path());
        let root = File::open(temp.path()).expect("root descriptor");
        let opened = open(&root).expect("fixture open");
        let id = "0".repeat(64);
        let mut current = current(&id, "filed", 0);
        current["kind"] = json!("door-before-effect");
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        write
            .set_current(&id, None, &current)
            .expect("first changed row");
        write
            .add_run_member("run", &id)
            .expect("second changed row");
        assert!(write.add_alias("run", "other:wrong", &id).is_err());
        assert!(write.commit().is_err());
        let current_key = Key::new(Table::Requests, vec![name(&id)]).expect("request key");
        let member_key =
            Key::new(Table::RunMembers, vec![name("run"), name(&id)]).expect("member key");
        assert_eq!(opened.row(&current_key, &FixtureDomains), Ok(None));
        assert_eq!(opened.row(&member_key, &FixtureDomains), Ok(None));
        assert_eq!(opened.generation(), Ok(0));
        drop(opened);
        let reopened = open(&root).expect("reopen after aborted write");
        assert_eq!(reopened.row(&current_key, &FixtureDomains), Ok(None));
    }

    /// ´test:unit:changed-current-refuses-missing-required-reference´
    #[test]
    fn changed_current_refuses_missing_required_reference() {
        let temp = tempfile::tempdir().expect("fixture root");
        fixture(temp.path());
        let root = File::open(temp.path()).expect("root descriptor");
        let opened = open(&root).expect("fixture open");
        let id = "0".repeat(64);
        let filed = current(&id, "filed", 0);
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        write
            .set_current(&id, None, &filed)
            .expect("schema-valid current");
        write
            .append_history(&id, 0, &history(&"1".repeat(32), None, &filed))
            .expect("tip history");
        let error = write
            .commit()
            .expect_err("missing body payload refuses whole commit");
        assert_eq!(error.class, "request-store-integrity");
        let key = Key::new(Table::Requests, vec![name(&id)]).expect("current key");
        assert_eq!(opened.row(&key, &FixtureDomains), Ok(None));
        assert_eq!(opened.generation(), Ok(0));

        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        write
            .add_payload(&id, "body/0", &json!({}))
            .expect("body payload");
        write
            .set_current(&id, None, &filed)
            .expect("schema-valid current");
        let error = write
            .commit()
            .expect_err("missing tip history refuses whole commit");
        assert_eq!(error.class, "request-store-conflict");
        assert!(error.detail.contains("current tip history absent"));
        assert_eq!(opened.row(&key, &FixtureDomains), Ok(None));
        assert_eq!(opened.generation(), Ok(0));
    }

    /// ´test:unit:uncommitted-index-batch-disappears-on-reopen´
    #[test]
    fn uncommitted_index_batch_disappears_on_reopen() {
        let temp = tempfile::tempdir().expect("fixture root");
        fixture(temp.path());
        let root = File::open(temp.path()).expect("root descriptor");
        let id = "0".repeat(64);
        {
            let opened = open(&root).expect("fixture open");
            let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
            write
                .set_current(&id, None, &current(&id, "filed", 0))
                .expect("write request");
            write.add_run_member("run", &id).expect("write member");
            drop(write);
        }
        let reopened = open(&root).expect("reopen after interrupted write");
        let request = Key::new(Table::Requests, vec![name(&id)]).expect("request key");
        let member = Key::new(Table::RunMembers, vec![name("run"), name(&id)]).expect("member key");
        assert_eq!(reopened.row(&request, &FixtureDomains), Ok(None));
        assert_eq!(reopened.row(&member, &FixtureDomains), Ok(None));
        assert_eq!(reopened.generation(), Ok(0));
    }

    struct ChargedDoorFixture {
        _temp: tempfile::TempDir,
        opened: super::super::Opened,
        id: String,
        current: Value,
        rows: Vec<(Key, Value)>,
        current_key: Key,
        history_key: Key,
    }

    impl ChargedDoorFixture {
        fn stage_next(&self, write: &mut Mutation<'_>) {
            let mut next = self.current.clone();
            next["body"] = json!("body/1");
            next["history_tip"] = json!(1);
            next["logical_bytes"] = json!(0);
            write
                .add_payload(&self.id, "body/1", &json!({"class":"first"}))
                .expect("next body");
            write
                .set_current(&self.id, Some(&self.current), &next)
                .expect("next current");
            write
                .append_history(&self.id, 1, &history(&"2".repeat(32), Some(0), &next))
                .expect("next event");
        }

        fn assert_unchanged(&self) {
            for (key, value) in &self.rows {
                assert_eq!(
                    self.opened.row(key, &FixtureDomains),
                    Ok(Some(value.clone())),
                    "{} total stayed committed",
                    key.table().name()
                );
            }
            let current = self
                .opened
                .row(&self.current_key, &FixtureDomains)
                .expect("checked current")
                .expect("committed current");
            let event = self
                .opened
                .row(&self.history_key, &FixtureDomains)
                .expect("checked tip")
                .expect("committed tip");
            assert_eq!(event["current"]["logical_bytes"], current["logical_bytes"]);
            assert_eq!(self.opened.generation(), Ok(1));
        }
    }

    #[allow(clippy::too_many_lines)] // The fixture creates the four separately checked accounting rows.
    fn charged_door_fixture() -> ChargedDoorFixture {
        let temp = tempfile::tempdir().expect("fixture root");
        fixture(temp.path());
        let root = File::open(temp.path()).expect("root descriptor");
        let opened = open(&root).expect("fixture open");
        let id = "0".repeat(64);
        let mut current = current(&id, "filed", 0);
        current["kind"] = json!("door-before-effect");
        let (event, _) = super::super::open::tests::charged_initial(
            &mut current,
            &json!({"class":"first"}),
            &"1".repeat(32),
        );
        let current_key = Key::new(Table::Requests, vec![name(&id)]).expect("current key");
        let history_key =
            Key::new(Table::History, vec![name(&id), Field::Unsigned(0)]).expect("tip key");
        let run_key = Key::new(Table::Runs, vec![name("run")]).expect("run key");
        let class_key = Key::new(Table::Policy, vec![name("class"), name("first"), name("")])
            .expect("class key");
        let capacity_key = Key::new(Table::Policy, vec![name("capacity"), name(""), name("")])
            .expect("capacity key");
        let summary = json!({"state":"live","custody":".launch-run","live":1,"pending":1,"corrections":0,"unpublished":0,"logical_bytes":0});
        let class = json!({"live":1,"corrections":0,"unpublished":0,"logical_bytes":0});
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        write
            .add_payload(&id, "body/0", &json!({"class":"first"}))
            .expect("body");
        write.set_current(&id, None, &current).expect("current");
        write.append_history(&id, 0, &event).expect("history");
        write
            .set_pending("door-before-effect", "filed", 1, &id, true)
            .expect("pending");
        write.add_run_member("run", &id).expect("member");
        write.set_run("run", None, &summary).expect("run");
        write
            .set_class_summary("first", None, &class)
            .expect("class");
        write.adjust_live_count(1).expect("live count");
        write
            .adjust_kind_count("door-before-effect", "filed", 1)
            .expect("kind count");
        assert_eq!(write.commit(), Ok(1));
        let keys = [current_key.clone(), run_key, class_key, capacity_key];
        let rows = keys
            .into_iter()
            .map(|key| {
                let value = opened
                    .row(&key, &FixtureDomains)
                    .expect("checked total")
                    .expect("accounting row");
                (key, value)
            })
            .collect();
        current = opened
            .row(&current_key, &FixtureDomains)
            .expect("checked current")
            .expect("committed current");
        ChargedDoorFixture {
            _temp: temp,
            opened,
            id,
            current,
            rows,
            current_key,
            history_key,
        }
    }

    /// ´test:unit:prepared-admission-drop-preserves-accounting´
    #[test]
    fn prepared_admission_drop_preserves_accounting() {
        let fixture = charged_door_fixture();
        let mut write = fixture
            .opened
            .begin_mutation(&FixtureDomains)
            .expect("write lock");
        fixture.stage_next(&mut write);
        let prepared = write.prepare_totals().expect("admission view");
        assert!(prepared.requests.contains_key(&fixture.id));
        assert!(prepared.runs.contains_key("run"));
        drop(write); // Admission refuses; no commit is attempted.
        fixture.assert_unchanged();
    }

    /// ´test:unit:refused-last-member-preserves-accounting´
    #[test]
    fn refused_last_member_preserves_accounting() {
        let fixture = charged_door_fixture();
        let mut write = fixture
            .opened
            .begin_mutation(&FixtureDomains)
            .expect("write lock");
        fixture.stage_next(&mut write);
        write.prepare_totals().expect("admission view");
        assert!(
            write
                .set_pending("door-before-effect", "marked", 1, &fixture.id, true)
                .is_err()
        );
        assert!(write.commit().is_err());
        fixture.assert_unchanged();
    }

    /// ´test:unit:retained-charge-recount-and-class-transfer´
    #[allow(clippy::too_many_lines)] // The explicit charge calculation and both committed states belong together.
    #[test]
    fn retained_charge_recount_and_class_transfer() {
        fn fixture_charge(key: &Key, value: &Value) -> u64 {
            u64::try_from(
                key.encode().len() + 36 + serde_json::to_vec(value).expect("fixture JSON").len(),
            )
            .expect("fixture charge")
        }
        let temp = tempfile::tempdir().expect("fixture root");
        fixture(temp.path());
        let root = File::open(temp.path()).expect("root descriptor");
        let opened = open(&root).expect("fixture open");
        let id = "0".repeat(64);
        let operation = "1".repeat(32);
        let current_key = Key::new(Table::Requests, vec![name(&id)]).expect("current key");
        let payload_key =
            Key::new(Table::Payloads, vec![name(&id), name("body/0")]).expect("payload key");
        let history_key =
            Key::new(Table::History, vec![name(&id), Field::Unsigned(0)]).expect("history key");
        let mut zero_current = current(&id, "filed", 0);
        zero_current["kind"] = json!("door-before-effect");
        let zero_history = history(&operation, None, &zero_current);
        let payload = json!({"class":"first"});
        let request_charge = fixture_charge(&current_key, &zero_current)
            + fixture_charge(&payload_key, &payload)
            + fixture_charge(&history_key, &zero_history);
        let mut charged_current = zero_current;
        charged_current["logical_bytes"] = json!(request_charge);
        let charged_history = history(&operation, None, &charged_current);
        let run_zero = json!({"state":"live","custody":".launch-run","live":1,"pending":1,"corrections":0,"unpublished":0,"logical_bytes":0});
        let mut run = run_zero.clone();
        run["logical_bytes"] = json!(request_charge);
        let class_zero = json!({"live":1,"corrections":0,"unpublished":0,"logical_bytes":0});
        let mut class = class_zero.clone();
        class["logical_bytes"] = json!(request_charge);
        let run_key = Key::new(Table::Runs, vec![name("run")]).expect("run key");
        let run_member_key =
            Key::new(Table::RunMembers, vec![name("run"), name(&id)]).expect("member key");
        let pending_key = Key::new(
            Table::Pending,
            vec![
                name("door-before-effect"),
                name("filed"),
                Field::Unsigned(1),
                name(&id),
            ],
        )
        .expect("pending key");
        let first_key = Key::new(Table::Policy, vec![name("class"), name("first"), name("")])
            .expect("first class key");
        let second_key = Key::new(Table::Policy, vec![name("class"), name("second"), name("")])
            .expect("second class key");
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        write
            .add_payload(&id, "body/0", &payload)
            .expect("retained payload");
        write
            .set_current(&id, None, &{
                let mut proposed = charged_current.clone();
                proposed["logical_bytes"] = json!(7);
                proposed
            })
            .expect("charged current");
        write
            .append_history(&id, 0, &charged_history)
            .expect("retained history");
        write
            .set_pending("door-before-effect", "filed", 1, &id, true)
            .expect("retained pending");
        write.add_run_member("run", &id).expect("run member");
        write
            .set_run("run", None, &{
                let mut proposed = run.clone();
                proposed["logical_bytes"] = json!(7);
                proposed
            })
            .expect("run charge");
        write
            .set_class_summary("first", None, &{
                let mut proposed = class.clone();
                proposed["logical_bytes"] = json!(7);
                proposed
            })
            .expect("first class charge");
        assert_eq!(write.adjust_live_count(1), Ok(1));
        assert_eq!(
            write.adjust_kind_count("door-before-effect", "filed", 1),
            Ok(1)
        );
        let prepared = write.prepare_totals().expect("prepared admission totals");
        assert_eq!(prepared.requests.get(&id), Some(&request_charge));
        assert_eq!(prepared.runs.get("run"), Some(&request_charge));
        assert_eq!(write.commit(), Ok(1));
        let capacity = Key::new(Table::Policy, vec![name("capacity"), name(""), name("")])
            .expect("capacity key");
        let store_charge = 2706
            + request_charge
            + fixture_charge(&pending_key, &Value::Null)
            + fixture_charge(&run_member_key, &Value::Null)
            + fixture_charge(&run_key, &run_zero)
            + fixture_charge(&first_key, &class_zero);
        assert_eq!(
            opened
                .row(&capacity, &FixtureDomains)
                .expect("checked capacity")
                .expect("capacity row")["logical_bytes"],
            store_charge
        );
        assert_eq!(
            opened
                .row(&current_key, &FixtureDomains)
                .expect("checked current")
                .expect("current row")["logical_bytes"],
            request_charge
        );
        assert_eq!(
            opened
                .row(&run_key, &FixtureDomains)
                .expect("checked run")
                .expect("run row")["logical_bytes"],
            request_charge
        );
        assert_eq!(
            opened
                .row(&first_key, &FixtureDomains)
                .expect("checked first class")
                .expect("first class row")["logical_bytes"],
            request_charge
        );
        let mut wrong_before = charged_current.clone();
        wrong_before["logical_bytes"] = json!(7);
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        let error = write
            .set_current(&id, Some(&wrong_before), &charged_current)
            .expect_err("the prior total remains an exact precondition");
        assert_eq!(error.class, "request-store-conflict");
        drop(write);
        let mut malformed_run = run.clone();
        malformed_run["logical_bytes"] = json!("wrong");
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        assert!(write.set_run("run", Some(&run), &malformed_run).is_err());
        assert_eq!(opened.generation(), Ok(1));
        drop(write);

        // The validated body names the new class; retained entries stay charged.
        let mut first_after = class.clone();
        first_after["logical_bytes"] = json!(0);
        first_after["live"] = json!(0);
        let next_payload = json!({"class":"second"});
        let next_payload_key =
            Key::new(Table::Payloads, vec![name(&id), name("body/1")]).expect("next body key");
        let next_history_key = Key::new(Table::History, vec![name(&id), Field::Unsigned(1)])
            .expect("next history key");
        let mut next_current = charged_current.clone();
        next_current["body"] = json!("body/1");
        next_current["history_tip"] = json!(1);
        next_current["logical_bytes"] = json!(0);
        let zero_next_history = history(&operation, Some(0), &next_current);
        let next_charge = request_charge
            + fixture_charge(&next_payload_key, &next_payload)
            + fixture_charge(&next_history_key, &zero_next_history);
        next_current["logical_bytes"] = json!(next_charge);
        let mut copied_with_stale_total = next_current.clone();
        copied_with_stale_total["logical_bytes"] = json!(request_charge);
        let mut wrong_history_total = history(&operation, Some(0), &next_current);
        wrong_history_total["current"]["logical_bytes"] = json!(7);
        let mut next_run = run.clone();
        next_run["logical_bytes"] = json!(next_charge);
        let mut next_class = class.clone();
        next_class["logical_bytes"] = json!(next_charge);
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        write
            .add_payload(&id, "body/1", &next_payload)
            .expect("new class body");
        write
            .set_current(&id, Some(&charged_current), &copied_with_stale_total)
            .expect("new class current with copied stale total");
        write
            .append_history(&id, 1, &wrong_history_total)
            .expect("new class history with wrong proposed snapshot total");
        write
            .set_run("run", Some(&run), &next_run)
            .expect("updated run charge");
        write
            .set_class_summary("first", Some(&class), &first_after)
            .expect("subtract first class");
        write
            .set_class_summary("second", None, &next_class)
            .expect("add second class");
        assert_eq!(write.commit(), Ok(2));
        let committed_current = opened
            .row(&current_key, &FixtureDomains)
            .expect("checked changed current")
            .expect("changed current");
        let committed_tip = opened
            .row(&next_history_key, &FixtureDomains)
            .expect("checked changed tip")
            .expect("changed tip");
        assert_eq!(committed_current["logical_bytes"], next_charge);
        assert_eq!(committed_tip["current"]["logical_bytes"], next_charge);
        assert_eq!(
            opened
                .row(&first_key, &FixtureDomains)
                .expect("checked first")
                .expect("first row")["logical_bytes"],
            0
        );
        assert_eq!(
            opened
                .row(&second_key, &FixtureDomains)
                .expect("checked second")
                .expect("second row")["logical_bytes"],
            next_charge
        );
        assert_eq!(
            opened
                .row(&capacity, &FixtureDomains)
                .expect("checked capacity")
                .expect("capacity row")["logical_bytes"],
            store_charge
                + fixture_charge(&second_key, &class_zero)
                + fixture_charge(&next_payload_key, &next_payload)
                + fixture_charge(&next_history_key, &zero_next_history)
        );
        let mut retired = next_run.clone();
        retired["state"] = json!("retired");
        retired["custody"] = json!(".retired-run");
        retired["live"] = json!(0);
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        let mut retired_class = next_class.clone();
        retired_class["live"] = json!(0);
        write
            .set_class_summary("second", Some(&next_class), &retired_class)
            .expect("retired class count");
        assert_eq!(write.adjust_live_count(-1), Ok(0));
        write
            .set_run("run", Some(&next_run), &retired)
            .expect("retire run without dropping charge");
        assert_eq!(write.commit(), Ok(3));
        assert_eq!(
            opened
                .row(&run_key, &FixtureDomains)
                .expect("checked retired run")
                .expect("retired row")["logical_bytes"],
            next_charge
        );
        assert_eq!(
            opened
                .row(&capacity, &FixtureDomains)
                .expect("checked retired capacity")
                .expect("capacity row")["live"],
            0
        );
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        write.prepare_totals().expect("empty prepared view");
        write
            .add_payload(&id, "body/2", &json!({"class":"second"}))
            .expect("new charge after preparation");
        let error = write
            .commit()
            .expect_err("later charge invalidates admission view");
        assert_eq!(error.class, "request-store-conflict");
        assert_eq!(opened.generation(), Ok(3));
    }

    /// ´test:unit:approval-and-unresolved-memberships-change-atomically´
    #[allow(clippy::too_many_lines)] // The retained member completes this atomic fixture.
    #[test]
    fn approval_and_unresolved_memberships_change_atomically() {
        let temp = tempfile::tempdir().expect("fixture root");
        fixture(temp.path());
        let root = File::open(temp.path()).expect("root descriptor");
        let opened = open(&root).expect("fixture open");
        let event_id = "event";
        let id = crate::request_id(event_id.as_bytes());
        let operation = "1".repeat(32);
        let mut current = current(&id, "filed", 0);
        current["run"] = json!(event_id);
        let body = json!({});
        let current_key = Key::new(Table::Requests, vec![name(&id)]).expect("current key");
        let body_key =
            Key::new(Table::Payloads, vec![name(&id), name("body/0")]).expect("body key");
        let history_key =
            Key::new(Table::History, vec![name(&id), Field::Unsigned(0)]).expect("history key");
        let mut event = json!({"operation_id":operation,"previous":null,"current":current,"journal":{"event":"escalated","event_id":event_id}});
        let charge = super::super::entry_charge(&current_key, &current).expect("current charge")
            + super::super::entry_charge(&body_key, &body).expect("body charge")
            + super::super::entry_charge(&history_key, &event).expect("history charge");
        current["logical_bytes"] = json!(charge);
        event["current"] = current.clone();
        let approval = Key::new(
            Table::Approvals,
            vec![
                name("scope"),
                name("loop"),
                name("role"),
                name("tool"),
                name("cwd"),
                name(&"2".repeat(64)),
                name(&"3".repeat(64)),
                Field::OptionalString(None),
                Field::OptionalString(None),
                Field::Unsigned(0),
                name(event_id),
            ],
        )
        .expect("approval key");
        let value = json!({"source":{"request_id":id,"ordinal":0},"disposition":{"request_id":id,"ordinal":1}});
        let unresolved = json!({"claim":true,"effect":false,"reply":false,"publication":true});
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        write.add_payload(&id, "body/0", &body).expect("payload");
        write.set_current(&id, None, &current).expect("current");
        write
            .append_history(&id, 0, &event)
            .expect("history evidence");
        write
            .set_pending("permission-case", "filed", 1, &id, true)
            .expect("approval pending");
        write.add_run_member(event_id, &id).expect("run member");
        write
            .set_run(event_id, None, &json!({"state":"live","custody":format!(".launch-{event_id}"),"live":1,"pending":1,"corrections":0,"unpublished":0,"logical_bytes":charge}))
            .expect("run charge");
        assert_eq!(
            write.adjust_kind_count("permission-case", "filed", 1),
            Ok(1)
        );
        assert_eq!(write.commit(), Ok(1));
        let mut write = opened
            .begin_mutation(&FixtureDomains)
            .expect("decision lock");
        let prior = write
            .checked_row(&current_key)
            .expect("prior current")
            .expect("current row");
        let mut decided = prior.clone();
        decided["state"] = json!("triage-decided");
        decided["decision_state"] = json!("triage-decided");
        decided["decision"] = json!({"answer":{},"reason":"review"});
        decided["history_tip"] = json!(1);
        let mut disposition = history(&"2".repeat(32), Some(0), &decided);
        disposition["journal"] = json!({"event":"disposition","event_id":event_id,"eligible":true});
        write
            .set_current(&id, Some(&prior), &decided)
            .expect("first decision");
        write
            .append_history(&id, 1, &disposition)
            .expect("disposition");
        write
            .set_pending("permission-case", "filed", 1, &id, false)
            .expect("resolved pending");
        write
            .adjust_kind_count("permission-case", "filed", -1)
            .expect("filed count");
        write
            .adjust_kind_count("permission-case", "triage-decided", 1)
            .expect("decided count");
        let run_key = Key::new(Table::Runs, vec![name(event_id)]).expect("run key");
        let prior_run = write
            .checked_row(&run_key)
            .expect("prior run")
            .expect("run row");
        let mut settled_run = prior_run.clone();
        settled_run["pending"] = json!(0);
        write
            .set_run(event_id, Some(&prior_run), &settled_run)
            .expect("run settled");
        assert_eq!(write.allocate_approval_order(), Ok(0));
        write
            .change_approval(&approval, None, Some(&value))
            .expect("approval source");
        write
            .change_unresolved(&id, None, Some(&unresolved))
            .expect("unfinished work");
        assert_eq!(write.commit(), Ok(2));
        assert_eq!(
            opened.row(&approval, &FixtureDomains),
            Ok(Some(value.clone()))
        );
        let next_order =
            Key::new(Table::Metadata, vec![name("approval-order")]).expect("order key");
        assert_eq!(opened.row(&next_order, &FixtureDomains), Ok(Some(json!(1))));

        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        let changed = json!({"claim":true,"effect":false,"reply":false,"publication":false});
        assert!(write.change_unresolved(&id, Some(&changed), None).is_err());
        assert!(write.commit().is_err());

        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        write
            .change_approval(&approval, Some(&value), None)
            .expect("consume approval");
        append_consumption(&mut write, event_id);
        write
            .change_unresolved(&id, Some(&unresolved), None)
            .expect("remove settled member");
        assert_eq!(write.commit(), Ok(3));
        assert_eq!(opened.row(&approval, &FixtureDomains), Ok(None));
        let unresolved_key = Key::new(Table::Unresolved, vec![name(&id)]).expect("work key");
        assert_eq!(opened.row(&unresolved_key, &FixtureDomains), Ok(None));

        let absent = "4".repeat(64);
        let missing_reference = json!({"source":{"request_id":absent,"ordinal":0},"disposition":{"request_id":id,"ordinal":0}});
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        write
            .change_unresolved(&id, None, Some(&unresolved))
            .expect("preceding member");
        assert!(
            write
                .change_approval(&approval, None, Some(&missing_reference))
                .is_err()
        );
        assert!(write.commit().is_err());
        assert_eq!(opened.row(&unresolved_key, &FixtureDomains), Ok(None));
        assert_eq!(opened.generation(), Ok(3));
    }

    fn approval_fields(scope: &str) -> Vec<Field> {
        vec![
            name(scope),
            name("loop"),
            name("role"),
            name("tool"),
            name("cwd"),
            name(&"2".repeat(64)),
            name(&"3".repeat(64)),
            Field::OptionalString(None),
            Field::OptionalString(None),
        ]
    }

    fn approval_key(scope: &str, order: u64, event: &str) -> Key {
        let mut fields = approval_fields(scope);
        fields.extend([Field::Unsigned(order), name(event)]);
        Key::new(Table::Approvals, fields).expect("approval key")
    }

    #[allow(clippy::too_many_lines)] // Keep the full persisted approval fixture together.
    fn approval_fixture(
        count: usize,
    ) -> (
        tempfile::TempDir,
        super::super::Opened,
        KeyPrefix,
        Vec<Key>,
        Vec<Value>,
    ) {
        let temp = tempfile::tempdir().expect("fixture root");
        fixture(temp.path());
        let root = File::open(temp.path()).expect("root descriptor");
        let opened = open(&root).expect("fixture open");
        let events = ["first", "second", "third", "unrelated"];
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        for event_id in events {
            let id = crate::request_id(event_id.as_bytes());
            let mut filed = current(&id, "filed", 0);
            filed["run"] = json!(event_id);
            let mut source = history(&"1".repeat(32), None, &filed);
            source["journal"] = json!({"event":"escalated","event_id":event_id});
            write.add_payload(&id, "body/0", &json!({})).expect("body");
            write.set_current(&id, None, &filed).expect("current");
            write.append_history(&id, 0, &source).expect("source");
            write
                .set_pending("permission-case", "filed", 1, &id, true)
                .expect("pending");
            write.add_run_member(event_id, &id).expect("run member");
            write
                .set_run(event_id, None, &json!({"state":"live","custody":format!(".launch-{event_id}"),"live":1,"pending":1,"corrections":0,"unpublished":0,"logical_bytes":0}))
                .expect("run");
            write
                .adjust_kind_count("permission-case", "filed", 1)
                .expect("kind count");
        }
        write.commit().expect("source committed");
        let keys = vec![
            approval_key("scope", 0, "first"),
            approval_key("scope", 1, "second"),
            approval_key("scope", 2, "third"),
            approval_key(
                "other",
                u64::try_from(count).expect("member count"),
                "unrelated",
            ),
        ];
        let values = events
            .into_iter()
            .map(|event_id| {
                let id = crate::request_id(event_id.as_bytes());
                json!({"source":{"request_id":id,"ordinal":0},"disposition":{"request_id":id,"ordinal":1}})
            })
            .collect::<Vec<_>>();
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        for (index, event_id) in events.into_iter().enumerate() {
            let id = crate::request_id(event_id.as_bytes());
            let key = Key::new(Table::Requests, vec![name(&id)]).expect("current key");
            let prior = write
                .checked_row(&key)
                .expect("prior read")
                .expect("prior current");
            let mut next = prior.clone();
            next["history_tip"] = json!(1);
            next["state"] = json!("triage-decided");
            next["decision_state"] = json!("triage-decided");
            next["decision"] = json!({"answer":{},"reason":"review"});
            let mut disposition = history(&"2".repeat(32), Some(0), &next);
            let eligible = index < count || index == 3;
            disposition["journal"] =
                json!({"event":"disposition","event_id":event_id,"eligible":eligible});
            write
                .set_current(&id, Some(&prior), &next)
                .expect("next current");
            write
                .append_history(&id, 1, &disposition)
                .expect("disposition");
            write
                .set_pending("permission-case", "filed", 1, &id, false)
                .expect("resolved pending");
            write
                .adjust_kind_count("permission-case", "filed", -1)
                .expect("filed count");
            write
                .adjust_kind_count("permission-case", "triage-decided", 1)
                .expect("decided count");
            let run_key = Key::new(Table::Runs, vec![name(event_id)]).expect("run key");
            let run = write
                .checked_row(&run_key)
                .expect("run read")
                .expect("run row");
            let mut settled = run.clone();
            settled["pending"] = json!(0);
            write
                .set_run(event_id, Some(&run), &settled)
                .expect("run settled");
            if eligible {
                let expected_order = if index == 3 { count } else { index };
                assert_eq!(
                    write.allocate_approval_order(),
                    Ok(u64::try_from(expected_order).expect("member order"))
                );
                write
                    .change_approval(&keys[index], None, Some(&values[index]))
                    .expect("approval member");
            }
        }
        write.commit().expect("dispositions committed");
        let prefix = KeyPrefix::new(Table::Approvals, approval_fields("scope"))
            .expect("complete match prefix");
        (temp, opened, prefix, keys, values)
    }

    fn append_consumption(write: &mut Mutation<'_>, event_id: &str) {
        let id = crate::request_id(event_id.as_bytes());
        let key = Key::new(Table::Requests, vec![name(&id)]).expect("current key");
        let prior = write
            .checked_row(&key)
            .expect("prior read")
            .expect("current row");
        let ordinal = prior["history_tip"].as_u64().expect("history tip") + 1;
        let mut next = prior.clone();
        next["history_tip"] = json!(ordinal);
        let mut event = history(&"3".repeat(32), Some(ordinal - 1), &next);
        event["journal"] = json!({"event":"approval-consumed","event_id":event_id});
        write
            .set_current(&id, Some(&prior), &next)
            .expect("next current");
        write
            .append_history(&id, ordinal, &event)
            .expect("consumption event");
    }

    /// ´test:unit:paired-approval-consumption-commits-together´
    #[test]
    fn paired_approval_consumption_commits_together() {
        let (_temp, opened, _prefix, keys, values) = approval_fixture(1);
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        append_consumption(&mut write, "first");
        write
            .change_approval(&keys[0], Some(&values[0]), None)
            .expect("remove approval");
        assert_eq!(write.commit(), Ok(3));
        assert_eq!(opened.row(&keys[0], &FixtureDomains), Ok(None));
        let id = crate::request_id(b"first");
        let consumption =
            Key::new(Table::History, vec![name(&id), Field::Unsigned(2)]).expect("history key");
        assert!(
            opened
                .row(&consumption, &FixtureDomains)
                .expect("checked event")
                .is_some()
        );
    }

    /// ´test:unit:unpaired-approval-consumption-refuses-both-halves´
    #[test]
    fn unpaired_approval_consumption_refuses_both_halves() {
        let (_temp, opened, _prefix, keys, values) = approval_fixture(1);
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        write
            .change_approval(&keys[0], Some(&values[0]), None)
            .expect("remove approval");
        let error = write.commit().expect_err("unpaired removal");
        assert_eq!(error.class, "request-store-conflict");
        assert!(error.detail.contains("approval consumption absent"));
        assert_eq!(
            opened.row(&keys[0], &FixtureDomains),
            Ok(Some(values[0].clone()))
        );

        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        append_consumption(&mut write, "first");
        let error = write.commit().expect_err("unpaired event");
        assert_eq!(error.class, "request-store-conflict");
        assert!(
            error
                .detail
                .contains("approval consumption membership differs")
        );
        assert_eq!(opened.generation(), Ok(2));
    }

    /// ´test:unit:approval-consumption-cannot-hide-duplicate-or-reinsert´
    #[test]
    fn approval_consumption_cannot_hide_duplicate_or_reinsert() {
        let (_temp, opened, _prefix, keys, values) = approval_fixture(1);
        let id = crate::request_id(b"first");
        let current_key = Key::new(Table::Requests, vec![name(&id)]).expect("current key");
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        let prior = write
            .checked_row(&current_key)
            .expect("prior read")
            .expect("current row");
        let mut next = prior.clone();
        next["history_tip"] = json!(2);
        let mut duplicate = history(&"4".repeat(32), Some(1), &next);
        duplicate["journal"] = json!({"event":"disposition","event_id":"first","eligible":true});
        write
            .set_current(&id, Some(&prior), &next)
            .expect("next current");
        write
            .append_history(&id, 2, &duplicate)
            .expect("duplicate disposition");
        let error = write.commit().expect_err("later disposition");
        assert_eq!(error.class, "request-store-conflict");
        assert!(error.detail.contains("lacks first decision"));

        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        append_consumption(&mut write, "first");
        append_consumption(&mut write, "first");
        write
            .change_approval(&keys[0], Some(&values[0]), None)
            .expect("remove approval");
        let error = write.commit().expect_err("duplicate consumption");
        assert_eq!(error.class, "request-store-conflict");
        assert!(error.detail.contains("duplicate approval consumption"));

        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        write
            .change_approval(&keys[0], Some(&values[0]), None)
            .expect("remove approval");
        append_consumption(&mut write, "first");
        write
            .change_approval(&keys[0], None, Some(&values[0]))
            .expect("reinsert approval");
        let error = write.commit().expect_err("reinsert concealment");
        assert_eq!(error.class, "request-store-conflict");
        assert!(error.detail.contains("membership recreated"));
        assert_eq!(
            opened.row(&keys[0], &FixtureDomains),
            Ok(Some(values[0].clone()))
        );
        assert_eq!(opened.generation(), Ok(2));
    }

    /// ´test:unit:approval-insertion-needs-its-first-decision-transition´
    #[test]
    fn approval_insertion_needs_its_first_decision_transition() {
        let (_temp, opened, _prefix, keys, values) = approval_fixture(0);
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        write
            .change_approval(&keys[0], None, Some(&values[0]))
            .expect("late approval row");
        let error = write.commit().expect_err("decision was committed already");
        assert_eq!(error.class, "request-store-conflict");
        assert!(error.detail.contains("approval first decision absent"));
        assert_eq!(opened.row(&keys[0], &FixtureDomains), Ok(None));
    }

    /// ´test:unit:consumption-agreement-reads-only-affected-keys´
    #[test]
    fn consumption_agreement_reads_only_affected_keys() {
        let (_temp, opened, _prefix, keys, values) = approval_fixture(3);
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        append_consumption(&mut write, "first");
        write
            .change_approval(&keys[0], Some(&values[0]), None)
            .expect("remove approval");
        let mut reads = Vec::new();
        write
            .check_consumption_agreement_with(|key| {
                reads.push(key.clone());
                write.checked_row(key)
            })
            .expect("paired agreement");
        let id = crate::request_id(b"first");
        let history = |ordinal| {
            Key::new(Table::History, vec![name(&id), Field::Unsigned(ordinal)])
                .expect("history key")
        };
        assert_eq!(reads, vec![history(2), history(0), history(0), history(1)]);
        assert_eq!(write.take_accessed_ranges(), Vec::new());
        assert_eq!(write.commit(), Ok(3));
    }

    /// ´test:unit:stored-disposition-contradiction-is-integrity´
    #[test]
    fn stored_disposition_contradiction_is_integrity() {
        let (_temp, opened, _prefix, keys, values) = approval_fixture(1);
        let id = crate::request_id(b"first");
        let key =
            Key::new(Table::History, vec![name(&id), Field::Unsigned(1)]).expect("disposition key");
        let mut event = opened
            .row(&key, &FixtureDomains)
            .expect("checked event")
            .expect("disposition");
        event["journal"]["event_id"] = json!("different");
        let bytes = super::super::envelope(&opened.identity, &key, &event, &FixtureDomains)
            .expect("valid changed envelope");
        let mut raw = opened.database.begin_write().expect("raw fixture write");
        raw.set_durability(redb::Durability::Immediate)
            .expect("fixture durability");
        let mut table = raw
            .open_table(redb::TableDefinition::<&[u8], &[u8]>::new("history"))
            .expect("history table");
        table
            .insert(key.encode().as_slice(), bytes.as_slice())
            .expect("changed disposition");
        drop(table);
        raw.commit().expect("durable stored fault");
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        append_consumption(&mut write, "first");
        write
            .change_approval(&keys[0], Some(&values[0]), None)
            .expect("remove approval");
        let error = write
            .commit()
            .expect_err("stored disposition contradicts key");
        assert_eq!(error.class, "request-store-integrity");
        assert!(
            error
                .detail
                .contains(&super::super::key_handle(&key.encode()))
        );
        assert_eq!(opened.generation(), Ok(2));
    }

    fn damage_approval(opened: &super::super::Opened, key: &Key) {
        let mut raw = opened.database.begin_write().expect("raw fixture write");
        raw.set_durability(redb::Durability::Immediate)
            .expect("fixture durability");
        let mut table = raw
            .open_table(redb::TableDefinition::<&[u8], &[u8]>::new("approvals"))
            .expect("approval table");
        let encoded = key.encode();
        let mut bytes = table
            .get(encoded.as_slice())
            .expect("raw lookup")
            .expect("approval bytes")
            .value()
            .to_vec();
        bytes[36] ^= 1;
        table
            .insert(encoded.as_slice(), bytes.as_slice())
            .expect("damaged value");
        drop(table);
        raw.commit().expect("durable damage");
    }

    /// ´test:unit:duplicate-escalation-in-one-batch-refuses-atomically´
    #[test]
    fn duplicate_escalation_in_one_batch_refuses_atomically() {
        let temp = tempfile::tempdir().expect("fixture root");
        fixture(temp.path());
        let root = File::open(temp.path()).expect("root descriptor");
        let opened = open(&root).expect("fixture open");
        let event_id = "duplicate-source";
        let id = crate::request_id(event_id.as_bytes());
        let current_key = Key::new(Table::Requests, vec![name(&id)]).expect("current key");
        let mut filed = current(&id, "filed", 0);
        filed["run"] = json!(event_id);
        let mut source = history(&"1".repeat(32), None, &filed);
        source["journal"] = json!({"event":"escalated","event_id":event_id});
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        write.add_payload(&id, "body/0", &json!({})).expect("body");
        write.set_current(&id, None, &filed).expect("current");
        write.append_history(&id, 0, &source).expect("first source");
        let prior = write
            .checked_row(&current_key)
            .expect("staged read")
            .expect("staged current");
        let mut next = prior.clone();
        next["history_tip"] = json!(1);
        let mut duplicate = history(&"2".repeat(32), Some(0), &next);
        duplicate["journal"] = json!({"event":"escalated","event_id":event_id});
        write
            .set_current(&id, Some(&prior), &next)
            .expect("second current");
        write
            .append_history(&id, 1, &duplicate)
            .expect("later duplicate");
        let error = write.commit().expect_err("later source refuses batch");
        assert_eq!(error.class, "request-store-conflict");
        assert!(
            error
                .detail
                .contains("escalation filing association differs")
        );
        assert_eq!(opened.generation(), Ok(0));
        assert_eq!(opened.row(&current_key, &FixtureDomains), Ok(None));
    }

    /// ´test:unit:escalation-canonical-request-binding-refuses´
    #[test]
    fn escalation_canonical_request_binding_refuses() {
        let temp = tempfile::tempdir().expect("fixture root");
        fixture(temp.path());
        let root = File::open(temp.path()).expect("root descriptor");
        let opened = open(&root).expect("fixture open");
        let id = "0".repeat(64);
        let mut filed = current(&id, "filed", 0);
        filed["run"] = json!("different-event");
        let mut source = history(&"1".repeat(32), None, &filed);
        source["journal"] = json!({"event":"escalated","event_id":"different-event"});
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        write.add_payload(&id, "body/0", &json!({})).expect("body");
        write.set_current(&id, None, &filed).expect("current");
        write.append_history(&id, 0, &source).expect("source");
        let error = write.commit().expect_err("wrong canonical ID refuses");
        assert_eq!(error.class, "request-store-conflict");
        assert!(
            error
                .detail
                .contains("escalation filing association differs")
        );
        assert_eq!(opened.generation(), Ok(0));
    }

    /// ´test:unit:approval-source-binding-classifies-proposed-and-stored-faults´
    #[test]
    fn approval_source_binding_classifies_proposed_and_stored_faults() {
        let (_temp, opened, prefix, keys, values) = approval_fixture(1);
        let mut wrong = values[0].clone();
        wrong["source"]["ordinal"] = json!(1);
        let added = approval_key("scope", 4, "first");
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        write
            .change_approval(&added, None, Some(&wrong))
            .expect("existing referenced row");
        let error = write.commit().expect_err("proposed source ordinal refuses");
        assert_eq!(error.class, "request-store-conflict");
        assert!(
            error
                .detail
                .contains("approval source is not initial history")
        );
        assert_eq!(opened.generation(), Ok(2));

        let id = crate::request_id(b"first");
        let source_key =
            Key::new(Table::History, vec![name(&id), Field::Unsigned(0)]).expect("source key");
        let mut changed = opened
            .row(&source_key, &FixtureDomains)
            .expect("checked source")
            .expect("source row");
        changed["journal"]["event_id"] = json!("changed");
        let bytes =
            super::super::envelope(&opened.identity, &source_key, &changed, &FixtureDomains)
                .expect("valid changed envelope");
        let mut raw = opened.database.begin_write().expect("raw fixture write");
        raw.set_durability(redb::Durability::Immediate)
            .expect("fixture durability");
        let mut table = raw
            .open_table(redb::TableDefinition::<&[u8], &[u8]>::new("history"))
            .expect("history table");
        table
            .insert(source_key.encode().as_slice(), bytes.as_slice())
            .expect("changed source");
        drop(table);
        raw.commit().expect("durable stored fault");
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        let error = write
            .select_approval(&prefix, |_| Ok(super::super::ApprovalStep::Select))
            .expect_err("committed source disagreement refuses");
        assert_eq!(error.class, "request-store-integrity");
        assert!(
            error
                .detail
                .contains(&super::super::key_handle(&source_key.encode()))
        );
        assert!(write.commit().is_err());
        assert_eq!(
            opened.row(&keys[0], &FixtureDomains),
            Ok(Some(values[0].clone()))
        );
    }

    /// ´test:unit:committed-approval-key-fault-stays-integrity-during-consumption´
    #[test]
    fn committed_approval_key_fault_stays_integrity_during_consumption() {
        let (_temp, opened, _prefix, keys, values) = approval_fixture(1);
        let wrong_key = approval_key("scope", 0, "wrong-event");
        let bytes =
            super::super::envelope(&opened.identity, &wrong_key, &values[0], &FixtureDomains)
                .expect("valid stored envelope");
        let mut raw = opened.database.begin_write().expect("raw fixture write");
        raw.set_durability(redb::Durability::Immediate)
            .expect("fixture durability");
        let mut table = raw
            .open_table(redb::TableDefinition::<&[u8], &[u8]>::new("approvals"))
            .expect("approval table");
        let old_encoded = keys[0].encode();
        let wrong_encoded = wrong_key.encode();
        table
            .remove(old_encoded.as_slice())
            .expect("remove old key");
        table
            .insert(wrong_encoded.as_slice(), bytes.as_slice())
            .expect("install inconsistent key");
        drop(table);
        raw.commit().expect("durable stored fault");

        let id = crate::request_id(b"first");
        let current_key = Key::new(Table::Requests, vec![name(&id)]).expect("current key");
        let before = opened
            .row(&current_key, &FixtureDomains)
            .expect("checked current");
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        write
            .change_approval(&wrong_key, Some(&values[0]), None)
            .expect("remove stored member");
        append_consumption(&mut write, "first");
        let error = write.commit().expect_err("committed key fault refuses");
        assert_eq!(error.class, "request-store-integrity");
        assert!(
            error
                .detail
                .contains(&super::super::key_handle(&wrong_encoded))
        );
        assert_eq!(opened.generation(), Ok(2));
        assert_eq!(opened.row(&current_key, &FixtureDomains), Ok(before));
        assert_eq!(
            opened.row(&wrong_key, &FixtureDomains),
            Ok(Some(values[0].clone()))
        );
    }

    struct NoPermissionInterpretation;

    impl NestedSchemas for NoPermissionInterpretation {
        fn kind(&self, name: &str) -> Option<bool> {
            FixtureDomains.kind(name)
        }

        fn valid(&self, domain: DomainValue<'_>, value: &Value) -> bool {
            FixtureDomains.valid(domain, value)
        }

        fn body(&self, kind: &str, body: &Value) -> bool {
            FixtureDomains.body(kind, body)
        }

        fn answer(&self, kind: &str, body: &Value, answer: &Value) -> bool {
            FixtureDomains.answer(kind, body, answer)
        }

        fn door_class(&self, kind: &str, body: &Value) -> Option<String> {
            FixtureDomains.door_class(kind, body)
        }
    }

    struct NoFollowupInterpretation;

    impl NestedSchemas for NoFollowupInterpretation {
        fn kind(&self, name: &str) -> Option<bool> {
            FixtureDomains.kind(name)
        }

        fn valid(&self, domain: DomainValue<'_>, value: &Value) -> bool {
            FixtureDomains.valid(domain, value)
        }

        fn body(&self, kind: &str, body: &Value) -> bool {
            FixtureDomains.body(kind, body)
        }

        fn answer(&self, kind: &str, body: &Value, answer: &Value) -> bool {
            FixtureDomains.answer(kind, body, answer)
        }

        fn door_class(&self, kind: &str, body: &Value) -> Option<String> {
            FixtureDomains.door_class(kind, body)
        }

        fn permission_escalation(
            &self,
            journal: &Value,
        ) -> Result<Option<PermissionEscalation>, crate::Error> {
            FixtureDomains.permission_escalation(journal)
        }
    }

    /// ´test:unit:owner-interpretation-refusals-retain-their-schema-class´
    #[test]
    fn owner_interpretation_refusals_retain_their_schema_class() {
        let (_temp, opened, prefix, keys, values) = approval_fixture(1);
        let no_source = NoPermissionInterpretation;
        let mut write = opened.begin_mutation(&no_source).expect("write lock");
        let error = write
            .select_approval(&prefix, |_| Ok(super::super::ApprovalStep::Select))
            .expect_err("owner without escalation interpretation refuses");
        assert_eq!(error.class, "request-store-schema");
        assert!(
            error
                .detail
                .contains("permission journal interpretation unavailable")
        );
        drop(write);

        let no_followup = NoFollowupInterpretation;
        let mut write = opened.begin_mutation(&no_followup).expect("write lock");
        write
            .change_approval(&keys[0], Some(&values[0]), None)
            .expect("remove approval");
        append_consumption(&mut write, "first");
        let error = write
            .commit()
            .expect_err("owner without followup interpretation refuses");
        assert_eq!(error.class, "request-store-schema");
        assert!(
            error
                .detail
                .contains("permission journal followup interpretation unavailable")
        );
        assert_eq!(opened.generation(), Ok(2));
        assert_eq!(
            opened.row(&keys[0], &FixtureDomains),
            Ok(Some(values[0].clone()))
        );
    }

    #[derive(Clone, Copy)]
    enum RejectedInterpretation {
        Escalation,
        Followup,
    }

    struct DifferingInterpretation {
        reject: RejectedInterpretation,
    }

    impl NestedSchemas for DifferingInterpretation {
        fn kind(&self, name: &str) -> Option<bool> {
            FixtureDomains.kind(name)
        }

        fn valid(&self, domain: DomainValue<'_>, value: &Value) -> bool {
            FixtureDomains.valid(domain, value)
        }

        fn body(&self, kind: &str, body: &Value) -> bool {
            FixtureDomains.body(kind, body)
        }

        fn answer(&self, kind: &str, body: &Value, answer: &Value) -> bool {
            FixtureDomains.answer(kind, body, answer)
        }

        fn door_class(&self, kind: &str, body: &Value) -> Option<String> {
            FixtureDomains.door_class(kind, body)
        }

        fn permission_escalation(
            &self,
            journal: &Value,
        ) -> Result<Option<PermissionEscalation>, crate::Error> {
            if matches!(self.reject, RejectedInterpretation::Escalation) {
                Err(crate::Error::new(
                    "request-store-conflict",
                    "owner escalation differs",
                ))
            } else {
                FixtureDomains.permission_escalation(journal)
            }
        }

        fn permission_followup(
            &self,
            journal: &Value,
        ) -> Result<Option<PermissionFollowup>, crate::Error> {
            if matches!(self.reject, RejectedInterpretation::Followup) {
                Err(crate::Error::new(
                    "requests-permission",
                    "owner followup differs",
                ))
            } else {
                FixtureDomains.permission_followup(journal)
            }
        }
    }

    /// ´test:unit:committed-escalation-interpretation-difference-is-integrity´
    #[test]
    fn committed_escalation_interpretation_difference_is_integrity() {
        let (_temp, opened, prefix, _keys, _values) = approval_fixture(1);
        let owner = DifferingInterpretation {
            reject: RejectedInterpretation::Escalation,
        };
        let mut write = opened.begin_mutation(&owner).expect("write lock");
        let error = write
            .select_approval(&prefix, |_| Ok(super::super::ApprovalStep::Select))
            .expect_err("committed escalation interpretation differs");
        let id = crate::request_id(b"first");
        let source_key =
            Key::new(Table::History, vec![name(&id), Field::Unsigned(0)]).expect("source key");
        assert_eq!(error.class, "request-store-integrity");
        assert!(
            error
                .detail
                .contains(&super::super::key_handle(&source_key.encode()))
        );
        assert_eq!(opened.generation(), Ok(2));
    }

    /// ´test:unit:proposed-followup-interpretation-difference-is-conflict´
    #[test]
    fn proposed_followup_interpretation_difference_is_conflict() {
        let (_temp, opened, _prefix, keys, values) = approval_fixture(1);
        let owner = DifferingInterpretation {
            reject: RejectedInterpretation::Followup,
        };
        let mut write = opened.begin_mutation(&owner).expect("write lock");
        write
            .change_approval(&keys[0], Some(&values[0]), None)
            .expect("remove approval");
        append_consumption(&mut write, "first");
        let error = write.commit().expect_err("proposed followup differs");
        assert_eq!(error.class, "request-store-conflict");
        assert!(error.detail.contains(&crate::request_id(b"first")));
        assert_eq!(opened.generation(), Ok(2));
    }

    struct NoPermissionCorrelation;

    impl NestedSchemas for NoPermissionCorrelation {
        fn kind(&self, name: &str) -> Option<bool> {
            FixtureDomains.kind(name)
        }

        fn valid(&self, domain: DomainValue<'_>, value: &Value) -> bool {
            FixtureDomains.valid(domain, value)
        }

        fn body(&self, kind: &str, body: &Value) -> bool {
            FixtureDomains.body(kind, body)
        }

        fn answer(&self, kind: &str, body: &Value, answer: &Value) -> bool {
            FixtureDomains.answer(kind, body, answer)
        }

        fn door_class(&self, kind: &str, body: &Value) -> Option<String> {
            FixtureDomains.door_class(kind, body)
        }

        fn permission_escalation(
            &self,
            journal: &Value,
        ) -> Result<Option<PermissionEscalation>, crate::Error> {
            FixtureDomains.permission_escalation(journal)
        }

        fn permission_followup(
            &self,
            journal: &Value,
        ) -> Result<Option<PermissionFollowup>, crate::Error> {
            FixtureDomains.permission_followup(journal)
        }
    }

    struct DifferingCommittedCorrelation {
        consumption_only: bool,
    }

    impl NestedSchemas for DifferingCommittedCorrelation {
        fn kind(&self, name: &str) -> Option<bool> {
            NoPermissionCorrelation.kind(name)
        }

        fn valid(&self, domain: DomainValue<'_>, value: &Value) -> bool {
            NoPermissionCorrelation.valid(domain, value)
        }

        fn body(&self, kind: &str, body: &Value) -> bool {
            NoPermissionCorrelation.body(kind, body)
        }

        fn answer(&self, kind: &str, body: &Value, answer: &Value) -> bool {
            NoPermissionCorrelation.answer(kind, body, answer)
        }

        fn door_class(&self, kind: &str, body: &Value) -> Option<String> {
            NoPermissionCorrelation.door_class(kind, body)
        }

        fn permission_escalation(
            &self,
            journal: &Value,
        ) -> Result<Option<PermissionEscalation>, crate::Error> {
            NoPermissionCorrelation.permission_escalation(journal)
        }

        fn permission_followup(
            &self,
            journal: &Value,
        ) -> Result<Option<PermissionFollowup>, crate::Error> {
            NoPermissionCorrelation.permission_followup(journal)
        }

        fn permission_correlates(
            &self,
            _: &Value,
            _: &Value,
            consumption: Option<&Value>,
        ) -> Result<(), crate::Error> {
            if self.consumption_only && consumption.is_none() {
                Ok(())
            } else {
                Err(crate::Error::new(
                    "request-store-conflict",
                    "fixture correlation differs",
                ))
            }
        }
    }

    /// ´test:unit:owner-correlation-schema-refusal-is-preserved´
    #[test]
    fn owner_correlation_schema_refusal_is_preserved() {
        let (_temp, opened, _prefix, keys, values) = approval_fixture(1);
        let owner = NoPermissionCorrelation;
        let mut write = opened.begin_mutation(&owner).expect("write lock");
        write
            .change_approval(&keys[0], Some(&values[0]), None)
            .expect("remove approval");
        append_consumption(&mut write, "first");
        let error = write.commit().expect_err("missing correlation refuses");
        assert_eq!(error.class, "request-store-schema");
        assert!(
            error
                .detail
                .contains("permission journal correlation unavailable")
        );
        assert_eq!(opened.generation(), Ok(2));
        assert_eq!(
            opened.row(&keys[0], &FixtureDomains),
            Ok(Some(values[0].clone()))
        );
    }

    /// ´test:unit:committed-correlation-difference-is-integrity´
    #[test]
    fn committed_correlation_difference_is_integrity() {
        let (_temp, opened, _prefix, keys, values) = approval_fixture(1);
        let id = crate::request_id(b"first");
        let disposition =
            Key::new(Table::History, vec![name(&id), Field::Unsigned(1)]).expect("disposition");
        let owner = DifferingCommittedCorrelation {
            consumption_only: false,
        };
        let mut write = opened.begin_mutation(&owner).expect("write lock");
        write
            .change_approval(&keys[0], Some(&values[0]), None)
            .expect("remove approval");
        append_consumption(&mut write, "first");
        let error = write.commit().expect_err("committed correlation refuses");
        assert_eq!(error.class, "request-store-integrity");
        assert!(
            error
                .detail
                .contains(&super::super::key_handle(&disposition.encode()))
        );
        assert_eq!(opened.generation(), Ok(2));
        assert_eq!(
            opened.row(&keys[0], &FixtureDomains),
            Ok(Some(values[0].clone()))
        );
    }

    /// ´test:unit:appended-consumption-correlation-difference-is-conflict´
    #[test]
    fn appended_consumption_correlation_difference_is_conflict() {
        let (_temp, opened, _prefix, keys, values) = approval_fixture(1);
        let owner = DifferingCommittedCorrelation {
            consumption_only: true,
        };
        let mut write = opened.begin_mutation(&owner).expect("write lock");
        write
            .change_approval(&keys[0], Some(&values[0]), None)
            .expect("remove approval");
        append_consumption(&mut write, "first");
        let error = write.commit().expect_err("appended consumption refuses");
        assert_eq!(error.class, "request-store-conflict");
        assert!(error.detail.contains("approval consumption differs"));
        assert_eq!(opened.generation(), Ok(2));
        assert_eq!(
            opened.row(&keys[0], &FixtureDomains),
            Ok(Some(values[0].clone()))
        );
    }

    /// ´test:unit:appended-disposition-correlation-difference-is-conflict´
    #[test]
    #[allow(clippy::too_many_lines)] // Stage a valid first decision so correlation is the only refusal.
    fn appended_disposition_correlation_difference_is_conflict() {
        let (_temp, opened, _prefix, _keys, _values) = approval_fixture(1);
        let event_id = "new-source";
        let id = crate::request_id(event_id.as_bytes());
        let mut filed = current(&id, "filed", 0);
        filed["run"] = json!(event_id);
        let mut source = history(&"1".repeat(32), None, &filed);
        source["journal"] = json!({"event":"escalated","event_id":event_id});
        let mut write = opened.begin_mutation(&FixtureDomains).expect("filing lock");
        write.add_payload(&id, "body/0", &json!({})).expect("body");
        write.set_current(&id, None, &filed).expect("current");
        write.append_history(&id, 0, &source).expect("source");
        write
            .set_pending("permission-case", "filed", 1, &id, true)
            .expect("pending");
        write.add_run_member(event_id, &id).expect("run member");
        write
            .set_run(event_id, None, &json!({"state":"live","custody":".launch-new-source","live":1,"pending":1,"corrections":0,"unpublished":0,"logical_bytes":0}))
            .expect("run");
        write
            .adjust_kind_count("permission-case", "filed", 1)
            .expect("filed count");
        assert_eq!(write.commit(), Ok(3));

        let current_key = Key::new(Table::Requests, vec![name(&id)]).expect("current key");
        let run_key = Key::new(Table::Runs, vec![name(event_id)]).expect("run key");
        let approval_key = approval_key("scope", 2, event_id);
        let owner = DifferingCommittedCorrelation {
            consumption_only: false,
        };
        let mut write = opened.begin_mutation(&owner).expect("decision lock");
        let prior = write
            .checked_row(&current_key)
            .expect("current read")
            .expect("current row");
        let mut next = prior.clone();
        next["history_tip"] = json!(1);
        next["state"] = json!("triage-decided");
        next["decision_state"] = json!("triage-decided");
        next["decision"] = json!({"answer":{},"reason":"review"});
        let mut disposition = history(&"2".repeat(32), Some(0), &next);
        disposition["journal"] = json!({"event":"disposition","event_id":event_id,"eligible":true});
        write
            .set_current(&id, Some(&prior), &next)
            .expect("next current");
        write
            .append_history(&id, 1, &disposition)
            .expect("disposition");
        write
            .set_pending("permission-case", "filed", 1, &id, false)
            .expect("resolved pending");
        write
            .adjust_kind_count("permission-case", "filed", -1)
            .expect("filed count");
        write
            .adjust_kind_count("permission-case", "triage-decided", 1)
            .expect("decided count");
        let run = write
            .checked_row(&run_key)
            .expect("run read")
            .expect("run row");
        let mut settled = run.clone();
        settled["pending"] = json!(0);
        write
            .set_run(event_id, Some(&run), &settled)
            .expect("run settled");
        assert_eq!(write.allocate_approval_order(), Ok(2));
        write
            .change_approval(
                &approval_key,
                None,
                Some(&json!({"source":{"request_id":id,"ordinal":0},"disposition":{"request_id":id,"ordinal":1}})),
            )
            .expect("approval member");
        let error = write.commit().expect_err("appended disposition refuses");
        assert_eq!(error.class, "request-store-conflict");
        assert!(error.detail.contains("permission disposition differs"));
        assert_eq!(opened.generation(), Ok(3));
        assert_eq!(opened.row(&current_key, &FixtureDomains), Ok(Some(prior)));
    }

    /// ´test:unit:escalation-agreement-reads-only-affected-keys´
    #[test]
    fn escalation_agreement_reads_only_affected_keys() {
        let (_temp, opened, _prefix, keys, values) = approval_fixture(3);
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        write
            .change_approval(&keys[0], Some(&values[0]), None)
            .expect("selected member removed");
        let mut reads = Vec::new();
        write
            .check_escalation_agreement_with(|key| {
                reads.push(key.clone());
                write.checked_row(key)
            })
            .expect("agreement over affected member");
        let id = crate::request_id(b"first");
        let history_key =
            Key::new(Table::History, vec![name(&id), Field::Unsigned(0)]).expect("source key");
        let current_key = Key::new(Table::Requests, vec![name(&id)]).expect("current key");
        assert_eq!(reads, vec![keys[0].clone(), history_key, current_key]);
        write.take_accessed_keys();
        let committed_reads = write.accessed_keys_after_commit();
        append_consumption(&mut write, "first");
        assert_eq!(write.commit(), Ok(3));
        for unrelated in ["second", "third", "unrelated"] {
            let unrelated_id = crate::request_id(unrelated.as_bytes());
            assert!(!committed_reads.borrow().iter().any(|key| {
                key.table() == Table::History && key.fields.first() == Some(&name(&unrelated_id))
            }));
        }
        assert_eq!(opened.row(&keys[0], &FixtureDomains), Ok(None));
    }

    /// ´test:unit:approval-visitor-stops-before-later-damage´
    #[test]
    fn approval_visitor_stops_before_later_damage() {
        let (_temp, opened, prefix, keys, values) = approval_fixture(3);
        damage_approval(&opened, &keys[2]);
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        let mut seen = Vec::new();
        let selected = write
            .select_approval(&prefix, |candidate| {
                seen.push(candidate.key().clone());
                let event_id = candidate.correlation().event_id.as_str();
                assert_eq!(candidate.source()["journal"]["event_id"], event_id);
                assert_eq!(candidate.disposition()["journal"]["event_id"], event_id);
                assert_eq!(
                    candidate.current()["id"],
                    crate::request_id(event_id.as_bytes())
                );
                Ok(if seen.len() == 2 {
                    super::super::ApprovalStep::Select
                } else {
                    super::super::ApprovalStep::Continue
                })
            })
            .expect("later damage is not read")
            .expect("selected candidate");
        assert_eq!(seen, keys[..2]);
        assert_eq!(selected.key(), &keys[1]);
        assert_eq!(selected.value(), &values[1]);
        assert_eq!(write.take_accessed_ranges(), vec![prefix.bounds()]);
        let accessed = write.take_accessed_keys();
        assert!(accessed.contains(&keys[0]));
        assert!(accessed.contains(&keys[1]));
        let selected_id = crate::request_id(b"second");
        let selected_current =
            Key::new(Table::Requests, vec![name(&selected_id)]).expect("current key");
        assert!(accessed.contains(&selected_current));
        assert!(!accessed.contains(&keys[2]));
        assert!(!accessed.contains(&keys[3]));
        write
            .change_approval(selected.key(), Some(selected.value()), None)
            .expect("consume after traversal");
        append_consumption(&mut write, "second");
        assert_eq!(write.commit(), Ok(3));
        assert_eq!(opened.row(&keys[1], &FixtureDomains), Ok(None));
        assert_eq!(
            opened.row(&keys[0], &FixtureDomains),
            Ok(Some(values[0].clone()))
        );
    }

    /// ´test:unit:approval-visitor-refuses-reached-damage-and-callback-error´
    #[test]
    fn approval_visitor_refuses_reached_damage_and_callback_error() {
        let (_temp, opened, prefix, keys, _value) = approval_fixture(3);
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        let error = write
            .select_approval(&prefix, |_| {
                Err(Error::new(
                    "request-store-conflict",
                    "owner correlation refusal",
                ))
            })
            .expect_err("owner refusal");
        assert_eq!(error.detail, "owner correlation refusal");
        assert!(write.commit().is_err());
        assert_eq!(opened.generation(), Ok(2));
        assert!(
            opened
                .row(&keys[0], &FixtureDomains)
                .expect("member")
                .is_some()
        );

        damage_approval(&opened, &keys[0]);
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        let error = write
            .select_approval(&prefix, |_| Ok(super::super::ApprovalStep::Select))
            .expect_err("reached damage refuses before callback");
        assert_eq!(error.class, "request-store-integrity");
        assert_eq!(write.take_accessed_ranges(), vec![prefix.bounds()]);
        assert!(write.commit().is_err());
        assert_eq!(opened.generation(), Ok(2));
    }

    /// ´test:unit:approval-audit-keeps-one-snapshot-without-consumption´
    #[test]
    fn approval_audit_keeps_one_snapshot_without_consumption() {
        let (_temp, opened, prefix, keys, values) = approval_fixture(3);
        let mut write = opened
            .begin_mutation(&FixtureDomains)
            .expect("audit snapshot");
        let selected = write
            .select_approval(&prefix, |_| Ok(super::super::ApprovalStep::Select))
            .expect("audit selection")
            .expect("candidate");
        assert_eq!(selected.key(), &keys[0]);
        assert_eq!(write.commit(), Ok(2));
        assert_eq!(
            opened.row(&keys[0], &FixtureDomains),
            Ok(Some(values[0].clone()))
        );
        assert_eq!(opened.generation(), Ok(2));
    }

    /// ´test:unit:approval-consumers-cannot-claim-one-member-twice´
    #[test]
    fn approval_consumers_cannot_claim_one_member_twice() {
        let (temp, opened, prefix, keys, _value) = approval_fixture(1);
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(3));
        let mut workers = Vec::new();
        for _ in 0..2 {
            let root = temp.path().to_path_buf();
            let prefix = prefix.clone();
            let barrier = std::sync::Arc::clone(&barrier);
            workers.push(std::thread::spawn(move || {
                let directory = File::open(root).expect("second descriptor");
                let peer = open(&directory).expect("peer open");
                barrier.wait();
                let mut write = peer
                    .begin_mutation(&FixtureDomains)
                    .expect("peer write lock");
                let selected = write
                    .select_approval(&prefix, |_| Ok(super::super::ApprovalStep::Select))
                    .expect("peer selection");
                if let Some(selected) = selected {
                    write
                        .change_approval(selected.key(), Some(selected.value()), None)
                        .expect("consume selected member");
                    append_consumption(&mut write, "first");
                    write.commit().expect("consume commit");
                    true
                } else {
                    write.commit().expect("empty peer commit");
                    false
                }
            }));
        }
        barrier.wait();
        let claimed = workers
            .into_iter()
            .map(|worker| worker.join().expect("peer result"))
            .filter(|claimed| *claimed)
            .count();
        assert_eq!(claimed, 1);
        assert_eq!(opened.row(&keys[0], &FixtureDomains), Ok(None));
        assert_eq!(opened.row(&keys[1], &FixtureDomains), Ok(None));
        assert_eq!(opened.generation(), Ok(3));
    }

    /// ´test:unit:shape-membership-delta-agrees-with-explicit-recount´
    #[test]
    fn shape_membership_delta_agrees_with_explicit_recount() {
        let temp = tempfile::tempdir().expect("fixture root");
        fixture(temp.path());
        let root = File::open(temp.path()).expect("root descriptor");
        let opened = open(&root).expect("fixture open");
        let id = "0".repeat(64);
        let mut current = current(&id, "filed", 0);
        let body = json!({});
        let (event, charge) =
            super::super::open::tests::charged_initial(&mut current, &body, &"1".repeat(32));
        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        write.add_payload(&id, "body/0", &body).expect("payload");
        write.set_current(&id, None, &current).expect("current");
        write.append_history(&id, 0, &event).expect("history");
        write
            .set_pending("permission-case", "filed", 1, &id, true)
            .expect("shape pending");
        write.add_run_member("run", &id).expect("run member");
        write
            .set_shape_member("class", "op", "old", &id, true)
            .expect("old member");
        write
            .set_shape("class", "op", "old", None, &shape_summary(1))
            .expect("old summary");
        write
            .add_learned_evidence("class", "op", "old", "allow", &id, 0)
            .expect("label source");
        write
            .set_run("run", None, &json!({"state":"live","custody":".launch-run","live":1,"pending":1,"corrections":0,"unpublished":0,"logical_bytes":charge}))
            .expect("run charge");
        write
            .adjust_kind_count("permission-case", "filed", 1)
            .expect("count");
        assert_eq!(write.commit(), Ok(1));

        let mut write = opened.begin_mutation(&FixtureDomains).expect("write lock");
        write
            .set_shape_member("class", "op", "old", &id, false)
            .expect("remove old member");
        write
            .set_shape_member("class", "op", "new", &id, true)
            .expect("new member");
        write
            .set_shape(
                "class",
                "op",
                "old",
                Some(&shape_summary(1)),
                &shape_summary(0),
            )
            .expect("subtract old contribution");
        write
            .set_shape("class", "op", "new", None, &shape_summary(1))
            .expect("add new contribution");
        assert_eq!(write.commit(), Ok(2));

        for shape in ["old", "new"] {
            let expected = u64::from(shape == "new");
            let key = Key::new(Table::Shapes, vec![name("class"), name("op"), name(shape)])
                .expect("shape key");
            let summary = opened
                .row(&key, &FixtureDomains)
                .expect("checked shape")
                .expect("shape summary");
            assert_eq!(summary["counts"]["requests"], expected);
        }
        let old_member = Key::new(
            Table::ShapeMembers,
            vec![name("class"), name("op"), name("old"), name(&id)],
        )
        .expect("old key");
        let new_member = Key::new(
            Table::ShapeMembers,
            vec![name("class"), name("op"), name("new"), name(&id)],
        )
        .expect("new key");
        assert_eq!(opened.row(&old_member, &FixtureDomains), Ok(None));
        assert_eq!(
            opened.row(&new_member, &FixtureDomains),
            Ok(Some(Value::Null))
        );
        let retained = Key::new(
            Table::LearnedEvidence,
            vec![
                name("class"),
                name("op"),
                name("old"),
                name("allow"),
                name(&id),
            ],
        )
        .expect("label key");
        assert!(
            opened
                .row(&retained, &FixtureDomains)
                .expect("checked evidence")
                .is_some()
        );
    }
}
