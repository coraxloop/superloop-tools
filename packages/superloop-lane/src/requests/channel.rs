//! Common requests transported through the private helper. This module owns
//! door source validation, projections, mode correction and service evidence.

use super::super::channel_client as client;

use execute_command::record::{CompletionDisposition, completion_disposition};
use request_core::{Collection, Decision, Kind, Request, State};
use serde_json::{Value, json};

use super::{LaneError, RequestRecord, Store, problem, read_leaf, replace_leaf};
use client::Client;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

#[cfg(test)]
#[path = "view_tests.rs"]
mod view_tests;

#[cfg(test)]
pub(super) fn with_test_client<T>(
    helper: &std::path::Path,
    registry: &std::path::Path,
    call: impl FnOnce() -> T,
) -> T {
    client::with_test_client(helper, registry, call)
}

const BINDING: &str = "requests-channel.json";
pub(super) type ProjectionIndex<'a> = HashMap<&'a str, &'a Request>;

fn lock_path(action: &str) -> &'static str {
    match action {
        "triage" => "collection_triage",
        "review" => "collection_review",
        "adjudicate" => "collection_adjudicate",
        _ => "collection_write",
    }
}

fn core(error: impl std::fmt::Display) -> LaneError {
    problem("requests-channel-refusal", error.to_string())
}

fn door_body(body: &Value) -> bool {
    body.as_object().is_some_and(|object| object.len() == 2)
        && body["source_id"] == body["record"]["id"]
        && RequestRecord::decode(body["record"].clone()).is_ok()
}

fn door_answer(_: &Value, answer: &Value) -> bool {
    answer.as_object().is_some_and(|object| object.len() == 1)
        && matches!(answer["outcome"].as_str(), Some("allow" | "refuse"))
}

fn object(value: &Value) -> bool {
    value.is_object()
}
fn permission_answer(_: &Value, answer: &Value) -> bool {
    answer.is_object()
}

fn kinds() -> [Kind<'static>; 4] {
    [
        request_core::gateway::kind(),
        Kind {
            name: "door-before-effect",
            service: true,
            body: door_body,
            answer: door_answer,
        },
        Kind {
            name: "door-after-effect",
            service: false,
            body: door_body,
            answer: door_answer,
        },
        Kind {
            name: "permission-case",
            service: false,
            body: object,
            answer: permission_answer,
        },
    ]
}

fn decode(value: Value) -> Result<Collection, LaneError> {
    let collection: Collection = serde_json::from_value(value).map_err(core)?;
    for row in &collection.requests {
        if matches!(
            row.kind.as_str(),
            "door-before-effect" | "door-after-effect"
        ) {
            RequestRecord::decode(row.body["record"].clone())?;
        }
    }
    collection.validate(&kinds()).map_err(core)?;
    Ok(collection)
}

fn common_id(loop_name: &str, source: &str) -> String {
    request_core::request_id(format!("door\0{loop_name}\0{source}").as_bytes())
}

pub(super) fn source(row: &Request) -> Result<RequestRecord, LaneError> {
    RequestRecord::decode(row.body["record"].clone())
}

fn check_source(record: &RequestRecord, saved: &RequestRecord) -> Result<(), LaneError> {
    for field in [
        "id",
        "loop",
        "run",
        "worker_uid",
        "class",
        "operation",
        "shape_key",
        "filed_at",
    ] {
        if record.value()[field] != saved.value()[field] {
            return Err(problem("requests-source-conflict", record.id()));
        }
    }
    Ok(())
}

fn same_execution_effect(left: &Value, right: &Value) -> bool {
    let mut left = left.clone();
    let mut right = right.clone();
    left["ending"]["final_write"] = Value::Null;
    right["ending"]["final_write"] = Value::Null;
    left == right
}

pub(super) fn project(
    record: &RequestRecord,
    row: &Request,
    at: &str,
) -> Result<RequestRecord, LaneError> {
    check_source(record, &source(row)?)?;
    if !record.value()["label"].is_null() && row.decision.is_none() {
        return Err(problem("requests-source-conflict", record.id()));
    }
    let mut value = record.value().clone();
    if matches!(row.state, State::Marked) {
        value["state"] = json!("marked");
        value["mark_reason"] = json!("common request review");
        value["review"] = row.review.as_ref().map_or(
            Value::Null,
            |review| json!({"id":review.review_id,"at":review.at}),
        );
    } else if let Some(decision) = &row.decision {
        if decision.reason.len() > 1024 {
            return Err(problem("requests-answer", &row.id));
        }
        let prior = &row.body["record"]["label"];
        let label_at = prior["at"].as_str().unwrap_or(at);
        let review_id = if row.decision_state == Some(State::Adjudicated) {
            row.review.as_ref().map(|review| review.review_id.as_str())
        } else {
            None
        };
        value["label"] = json!({"treatment":decision.answer["outcome"],"reason":decision.reason,"adjudicator":"requests-helper","at":label_at,"request_id":record.id(),"shape_key":value["shape_key"],"would_do":value["would_do"],"review_id":review_id});
        value["state"] = json!("adjudicated");
        value["decision_tier"] = json!("superloop");
        if row.decision_state == Some(State::Adjudicated) {
            value["review"] = row.review.as_ref().map_or(
                Value::Null,
                |review| json!({"id":review.review_id,"at":review.at}),
            );
        }
    }
    // The common commit may be newer than the compatibility custody projection.
    // Only the door owner can supply this validated effect evidence.
    if row.body["record"]["effect"]["state"] != "pending" {
        let final_write = value["effect"]["ending"]["final_write"].clone();
        let same_effect = same_execution_effect(&value["effect"], &row.body["record"]["effect"]);
        value["effect"] = row.body["record"]["effect"].clone();
        if same_effect
            && matches!(
                final_write.as_str(),
                Some("not-attempted" | "failed" | "succeeded-locally")
            )
        {
            value["effect"]["ending"]["final_write"] = final_write;
        }
    }
    RequestRecord::decode(value)
}

fn imported(record: &RequestRecord, loop_name: &str) -> Result<Request, LaneError> {
    let value = record.value();
    let after = value["mode"] == "allow" || value["state"] == "observed";
    let mut row = Request::filed(
        common_id(loop_name, record.id()),
        if after {
            "door-after-effect"
        } else {
            "door-before-effect"
        }
        .to_owned(),
        json!({"source_id":record.id(),"record":value}),
        value["worker_uid"].to_string(),
        record.run().to_owned(),
        value["filed_at"]
            .as_str()
            .and_then(|time| time.parse().ok())
            .ok_or_else(|| core("door filing time invalid"))?,
    );
    row.waiter_gone = !after
        && matches!(
            value["effect"]["reason"].as_str(),
            Some(
                "door-disconnect-refusal"
                    | "door-request-deadline"
                    | "door-abandoned"
                    | "door-handler-ended"
                    | "door-handler-panicked"
            )
        );
    if value["state"] == "marked" {
        row.state = State::Marked;
    }
    if value["state"] == "adjudicated" {
        row.decision = Some(Decision {
            answer: json!({"outcome":value["label"]["treatment"]}),
            reason: value["label"]["reason"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
        });
        row.decision_state = Some(State::TriageDecided);
        row.state = if after {
            State::TriageDecided
        } else {
            State::ServicePending
        };
        if !after && value["effect"]["state"] != "pending" {
            row.service_claim = Some(format!("legacy:{}", record.id()));
            row.service_result = Some(value["effect"].clone());
            row.state = State::Completed;
        }
    }
    Ok(row)
}

fn envelope(
    doors: &[Request],
    document: Option<&Value>,
    id: Option<&str>,
    pending: bool,
    now: u64,
) -> Value {
    json!({"schema":1,"records":doors,"document":document,"id":id,"pending":pending,"now_ns":now})
}

fn addressed_ids(id: Option<&str>, document: Option<&Value>) -> BTreeSet<String> {
    let mut ids = BTreeSet::new();
    if let Some(id) = id {
        ids.insert(id.to_owned());
    }
    if let Some(document) = document {
        if let Some(id) = document["id"].as_str() {
            ids.insert(id.to_owned());
        }
        if let Some(items) = document["items"].as_array() {
            ids.extend(
                items
                    .iter()
                    .filter_map(|item| item["id"].as_str().map(str::to_owned)),
            );
        }
    }
    ids
}

fn selected_command_doors(
    collection: &Collection,
    doors: Vec<Request>,
    addressed: &BTreeSet<String>,
) -> Vec<Request> {
    let saved = Store::channel_projection_index(collection);
    doors
        .into_iter()
        .filter(|row| {
            addressed.contains(&row.id)
                || saved
                    .get(row.id.as_str())
                    .is_some_and(|prior| prior.body != row.body)
        })
        .collect()
}

fn departed_door_waiter(row: &Request) -> bool {
    row.kind == "door-before-effect" && row.waiter_gone && row.state == State::ServicePending
}

fn project_changes(
    before: &Collection,
    next: &mut Collection,
    at: &str,
) -> Result<Vec<RequestRecord>, LaneError> {
    let sources = before
        .requests
        .iter()
        .map(|row| (row.id.as_str(), row))
        .collect::<std::collections::BTreeMap<_, _>>();
    let mut changed = Vec::new();
    for row in &mut next.requests {
        if row.kind.starts_with("door-") {
            let old = sources
                .get(row.id.as_str())
                .copied()
                .ok_or_else(|| core("preview source disappeared"))?;
            if old != row {
                let record = project(&source(old)?, row, at)?;
                row.body["record"] = record.value().clone();
                if old.decision != row.decision {
                    changed.push(record);
                }
            }
        }
    }
    next.validate(&kinds()).map_err(core)?;
    Ok(changed)
}

fn uncertain_named_observation(
    preimages: &[Value],
    preview_rows: &[Value],
    intended: &Collection,
    reread: &Value,
) -> Result<&'static str, LaneError> {
    let rows = reread["rows"]
        .as_array()
        .ok_or_else(|| core("named-row reread rows absent"))?;
    if rows.len() != preimages.len() {
        return Err(core("named-row reread count differs"));
    }
    let observed = rows
        .iter()
        .map(|row| {
            Ok((
                row["id"]
                    .as_str()
                    .ok_or_else(|| core("named-row reread identity absent"))?,
                row,
            ))
        })
        .collect::<Result<std::collections::BTreeMap<_, _>, LaneError>>()?;
    let preview = preview_rows
        .iter()
        .filter_map(|row| row["id"].as_str().map(|id| (id, row)))
        .collect::<std::collections::BTreeMap<_, _>>();
    let intended = intended
        .requests
        .iter()
        .map(|row| (row.id.as_str(), row))
        .collect::<std::collections::BTreeMap<_, _>>();
    let mut before_matches = true;
    let mut preview_matches = true;
    let mut submitted_matches = true;
    for preimage in preimages {
        let id = preimage["id"]
            .as_str()
            .ok_or_else(|| core("named preimage identity absent"))?;
        let row = observed
            .get(id)
            .ok_or_else(|| core("named-row reread identity differs"))?;
        before_matches &= row["token"] == preimage["token"];
        preview_matches &= &row["token"]
            == preview
                .get(id)
                .map_or(&preimage["token"], |answer| &answer["token"]);
        submitted_matches &= row["record"]
            == intended
                .get(id)
                .map(serde_json::to_value)
                .transpose()
                .map_err(core)?
                .unwrap_or(Value::Null);
    }
    Ok(if before_matches && submitted_matches {
        "named rows match both preimages and submitted result; the outcome is indistinguishable"
    } else if submitted_matches {
        "named rows match the submitted result"
    } else if before_matches {
        "named rows match the preimages; the submitted result is not observed"
    } else if preview_matches {
        "named rows match the helper preview but not the projected result"
    } else {
        "named rows are mixed or changed beyond the preview"
    })
}

impl Store {
    pub(super) fn channel_bound(&self) -> Result<bool, LaneError> {
        Ok(self.bound_client()?.is_some())
    }

    /// Translate a compatibility door identity to the common identifier.
    #[must_use]
    pub fn collection_id(&self, id: &str) -> String {
        if id.len() == 64
            && id
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            id.to_owned()
        } else {
            common_id(&self.loop_name, id)
        }
    }

    pub(super) fn rewrite_channel_plan(&self) -> Result<Value, LaneError> {
        let Some(client) = self.bound_client()? else {
            return Ok(Value::Null);
        };
        let before =
            client.call("--owner-rewrite-rows", "", &self.loop_name, None)?["rows"].clone();
        let rows = before
            .as_array()
            .ok_or_else(|| core("rewrite rows absent"))?;
        let mut after = Vec::with_capacity(rows.len());
        let mut changed = 0;
        for answer in rows {
            let mut row = answer["record"].clone();
            let converted = super::rewrite::convert_record(&row["body"]["record"])?;
            if converted.value()["loop"] != self.loop_name {
                return Err(core("rewrite channel loop differs"));
            }
            if converted.value() != &row["body"]["record"] {
                changed += 1;
            }
            row["body"]["record"] = converted.into_value();
            after.push(row);
        }
        let plan = json!({"binding":client.value(&self.loop_name),"before":before,"after":after,"changed":changed});
        if changed != 0 {
            let input = self.rewrite_channel_input(&plan, request_core::OWNER_INPUT_CAP)?;
            let preview = client.call_bytes(
                "--owner-bulk-preview",
                "rewrite-door",
                &self.loop_name,
                input,
            )?;
            if preview["selection"] != plan["before"]
                || preview["rows"]
                    .as_array()
                    .is_none_or(|rows| rows.len() != changed)
            {
                return Err(core("bulk rewrite preview differs from selected rows"));
            }
        }
        Ok(plan)
    }

    pub(super) fn rewrite_channel_check(&self, plan: &Value) -> Result<(), LaneError> {
        let current = self.bound_client()?;
        if plan.is_null() {
            return if current.is_none() {
                Ok(())
            } else {
                Err(core("rewrite channel appeared"))
            };
        }
        let client = current.ok_or_else(|| core("rewrite channel disappeared"))?;
        if client.value(&self.loop_name) != plan["binding"] {
            return Err(core("rewrite channel binding changed"));
        }
        let current =
            client.call("--owner-rewrite-rows", "", &self.loop_name, None)?["rows"].clone();
        let current_records = current
            .as_array()
            .ok_or_else(|| core("rewrite rows absent"))?
            .iter()
            .map(|row| row["record"].clone())
            .collect::<Vec<_>>();
        if current != plan["before"] && Value::Array(current_records) != plan["after"] {
            return Err(core("rewrite channel preimage changed"));
        }
        Ok(())
    }

    pub(super) fn rewrite_channel_input(
        &self,
        plan: &Value,
        cap: u64,
    ) -> Result<Vec<u8>, LaneError> {
        if plan.is_null() || plan["changed"] == 0 {
            return Ok(Vec::new());
        }
        let mut input = envelope(
            &[],
            None,
            None,
            false,
            request_core::now_ns().map_err(core)?,
        );
        input["scope"] = json!({"kinds":["door-before-effect","door-after-effect"],"operations":["rewrite-door"]});
        input["preimages"] = Value::Array(
            plan["before"]
                .as_array()
                .ok_or_else(|| core("rewrite preimages absent"))?
                .iter()
                .map(|row| json!({"id":row["id"],"token":row["token"]}))
                .collect(),
        );
        input["publication"] = plan["after"].clone();
        let bytes = serde_json::to_vec(&input).map_err(core)?;
        if bytes.len() as u64 > cap {
            return Err(problem(
                "requests-rewrite-refusal",
                format!(
                    "collection={} selected={} commit input bytes={} exceeds cap={cap}; this atomic rewrite cannot fit the helper-stage envelope; do not retry its pieces as an equivalent; no row changed",
                    self.loop_name,
                    plan["before"].as_array().map_or(0, Vec::len),
                    bytes.len()
                ),
            ));
        }
        Ok(bytes)
    }

    pub(super) fn rewrite_channel_apply(
        &self,
        plan: &Value,
        input: Vec<u8>,
    ) -> Result<(), LaneError> {
        self.rewrite_channel_check(plan)?;
        if plan.is_null() || plan["changed"] == 0 {
            return Ok(());
        }
        let client = Client::decode(&plan["binding"], &self.loop_name)?;
        let current = client.call("--owner-rewrite-rows", "", &self.loop_name, None)?;
        if Value::Array(
            current["rows"]
                .as_array()
                .ok_or_else(|| core("rewrite rows absent"))?
                .iter()
                .map(|row| row["record"].clone())
                .collect::<Vec<_>>(),
        ) == plan["after"]
        {
            return Ok(());
        }
        if let Some(key) = self.channel_view_key() {
            super::view::replace(key, None);
        }
        client.call_bytes(
            "--owner-bulk-commit",
            "rewrite-door",
            &self.loop_name,
            input,
        )?;
        let result = client.call("--owner-rewrite-rows", "", &self.loop_name, None)?;
        if Value::Array(
            result["rows"]
                .as_array()
                .ok_or_else(|| core("rewrite rows absent"))?
                .iter()
                .map(|row| row["record"].clone())
                .collect::<Vec<_>>(),
        ) != plan["after"]
        {
            return Err(core("rewrite channel publication differs"));
        }
        Ok(())
    }

    /// Translate a compatibility triage batch without bypassing the private helper.
    ///
    /// # Errors
    /// Refuses malformed, repeated, cross-run or invalid common transitions.
    pub fn collection_legacy_triage(
        &self,
        run: &str,
        decisions: &[Value],
    ) -> Result<usize, LaneError> {
        let mut items = Vec::new();
        for item in decisions {
            let id = item["id"]
                .as_str()
                .filter(|id| id.split_once(':').is_some_and(|(prefix, _)| prefix == run))
                .ok_or_else(|| core("legacy triage source id differs"))?;
            let size = item.as_object().map_or(0, serde_json::Map::len);
            let reason = item["reason"]
                .as_str()
                .filter(|reason| !reason.trim().is_empty())
                .ok_or_else(|| core("legacy triage reason absent"))?;
            items.push(match (item["action"].as_str(), size) {
                (Some("mark"), 3) => json!({"id":self.collection_id(id),"mark_for_review":true}),
                (Some("adjudicate"), 4) => json!({"id":self.collection_id(id),"decision":{"answer":{"outcome":item["treatment"]},"reason":reason}}),
                _ => return Err(core("legacy triage item fields differ")),
            });
        }
        self.collection_command(
            "triage",
            Some(&json!({"schema":1,"items":items})),
            None,
            false,
        )?["applied"]
            .as_u64()
            .and_then(|count| usize::try_from(count).ok())
            .ok_or_else(|| core("triage count absent"))
    }

    pub(super) fn collection_legacy_review(&self, id: &str) -> Result<RequestRecord, LaneError> {
        let result =
            self.collection_command("review", None, Some(&self.collection_id(id)), false)?;
        RequestRecord::decode(result["body"]["record"].clone())
    }

    pub(super) fn collection_legacy_adjudicate(
        &self,
        id: &str,
        review: &str,
        outcome: &str,
        reason: &str,
    ) -> Result<RequestRecord, LaneError> {
        let document = json!({"schema":1,"id":self.collection_id(id),"review_id":review,"decision":{"answer":{"outcome":outcome},"reason":reason}});
        let result = self.collection_command("adjudicate", Some(&document), None, false)?;
        RequestRecord::decode(result["body"]["record"].clone())
    }

    fn bound_client(&self) -> Result<Option<Client>, LaneError> {
        read_leaf(self.state_dir(), BINDING, self.owner, 4096)?
            .map(|bytes| {
                let value: Value = serde_json::from_slice(&bytes).map_err(core)?;
                Client::decode(&value, &self.loop_name)
            })
            .transpose()
    }

    fn channel_view_key(&self) -> Option<(u64, u64)> {
        let stat = nix::sys::stat::fstatat(
            self.state_dir(),
            super::LOCK_FILE,
            nix::fcntl::AtFlags::AT_SYMLINK_NOFOLLOW,
        )
        .ok()?;
        Some((stat.st_dev, stat.st_ino))
    }

    // Only door-row questions may use this view. Its tokens were returned by
    // the helper with those rows under this request-lock hold; permission and
    // gateway answers still come from the helper's live evaluation.
    fn channel_owner_read(&self, client: &Client) -> Result<Arc<Collection>, LaneError> {
        let key = self.channel_view_key();
        if let Some(collection) = key.and_then(super::view::get) {
            return Ok(collection);
        }
        let reply = client.call(
            "--owner-door-rows",
            "",
            &self.loop_name,
            Some(&json!({"schema":1,"runs":self.run_names()?})),
        )?;
        let rows = reply["rows"]
            .as_array()
            .ok_or_else(|| core("door helper rows absent"))?;
        let tokens = reply["tokens"]
            .as_array()
            .ok_or_else(|| core("door helper tokens absent"))?;
        if tokens.len() != rows.len() {
            return Err(core("door helper token count differs"));
        }
        let tokens = rows
            .iter()
            .zip(tokens)
            .map(|(row, token)| {
                Ok((
                    row["id"]
                        .as_str()
                        .ok_or_else(|| core("door helper identity absent"))?
                        .to_owned(),
                    token
                        .as_str()
                        .ok_or_else(|| core("door helper token absent"))?
                        .to_owned(),
                ))
            })
            .collect::<Result<BTreeMap<_, _>, LaneError>>()?;
        let collection = Arc::new(decode(json!({
            "schema":1,"revision":reply["revision"],"requests":reply["rows"]
        }))?);
        if let Some(key) = key {
            super::view::replace_with_tokens(key, collection.clone(), tokens);
        }
        #[cfg(test)]
        view_tests::after_read(client);
        Ok(collection)
    }

    fn channel_named(
        &self,
        client: &Client,
        id: &str,
    ) -> Result<Option<(Request, String)>, LaneError> {
        if let Some(key) = self.channel_view_key()
            && let Some(token) = super::view::token(key, id)
            && let Some(collection) = super::view::get(key)
            && let Some(row) = collection.requests.iter().find(|row| row.id == id)
        {
            return Ok(Some((row.clone(), token)));
        }
        let reply = client.call(
            "--owner-rows",
            "",
            &self.loop_name,
            Some(&json!({"schema":1,"ids":[id]})),
        )?;
        if reply["rows"].as_array().is_none_or(|rows| rows.len() != 1)
            || reply["rows"][0]["id"] != id
        {
            return Err(core("named helper answer differs"));
        }
        if reply["rows"][0]["record"].is_null() {
            return Ok(None);
        }
        let token = reply["rows"][0]["token"]
            .as_str()
            .ok_or_else(|| core("named helper token absent"))?
            .to_owned();
        let collection = decode(json!({
            "schema":1,"revision":reply["revision"],
            "requests":[reply["rows"][0]["record"]]
        }))?;
        Ok(collection
            .requests
            .into_iter()
            .next()
            .map(|row| (row, token)))
    }

    pub(super) fn channel_read(&self) -> Result<Option<Arc<Collection>>, LaneError> {
        self.bound_client()?
            .map(|client| self.channel_owner_read(&client))
            .transpose()
    }

    pub(super) fn channel_run_rows(&self, run: &str) -> Result<Option<Collection>, LaneError> {
        let Some(client) = self.bound_client()? else {
            return Ok(None);
        };
        let reply = client.call(
            "--owner-run-rows",
            "",
            &self.loop_name,
            Some(&json!({"schema":1,"run":run})),
        )?;
        let rows = reply["rows"]
            .as_array()
            .ok_or_else(|| core("complete run selection absent"))?;
        if reply["complete"] != true || reply["selected"] != rows.len() {
            return Err(core("run selection is incomplete"));
        }
        let collection = decode(json!({
            "schema":1,"revision":reply["revision"],"requests":rows
        }))?;
        if collection.requests.iter().any(|row| row.run != run) {
            return Err(core("run selection includes another run"));
        }
        Ok(Some(collection))
    }

    pub(super) fn channel_history_rows(&self) -> Result<Option<Collection>, LaneError> {
        let Some(client) = self.bound_client()? else {
            return Ok(None);
        };
        let reply = client.call("--owner-rewrite-rows", "", &self.loop_name, None)?;
        let rows = reply["rows"]
            .as_array()
            .ok_or_else(|| core("history door selection absent"))?;
        let collection = decode(json!({
            "schema":1,"revision":reply["revision"],
            "requests":rows.iter().map(|row| row["record"].clone()).collect::<Vec<_>>()
        }))?;
        if collection
            .requests
            .iter()
            .any(|row| !row.kind.starts_with("door-"))
        {
            return Err(core("history selection includes a foreign kind"));
        }
        Ok(Some(collection))
    }

    #[cfg(test)]
    pub(super) fn channel_project(
        &self,
        rows: &mut [RequestRecord],
        collection: Option<&Collection>,
    ) -> Result<(), LaneError> {
        let index = collection.map(Self::channel_projection_index);
        self.channel_project_indexed(rows, index.as_ref())
    }

    pub(super) fn channel_projection_index(collection: &Collection) -> ProjectionIndex<'_> {
        let mut index = HashMap::with_capacity(collection.requests.len());
        for row in &collection.requests {
            index.entry(row.id.as_str()).or_insert(row);
        }
        index
    }

    pub(super) fn channel_project_indexed(
        &self,
        rows: &mut [RequestRecord],
        index: Option<&ProjectionIndex<'_>>,
    ) -> Result<(), LaneError> {
        let Some(index) = index else {
            return Ok(());
        };
        for record in rows {
            let key = common_id(&self.loop_name, record.id());
            if let Some(row) = index.get(key.as_str()) {
                *record = project(record, row, "unrecorded")?;
            }
        }
        Ok(())
    }

    fn channel_doors(
        &self,
        collection: &Collection,
        runs: &[(String, u64, Vec<RequestRecord>)],
        only_pending: bool,
    ) -> Result<Vec<Request>, LaneError> {
        let mut doors = Vec::new();
        let index = Self::channel_projection_index(collection);
        for (_, _, records) in runs {
            for record in records {
                if !matches!(
                    record.value()["state"].as_str(),
                    Some("waiting" | "observed" | "marked" | "adjudicated")
                ) {
                    continue;
                }
                let id = common_id(&self.loop_name, record.id());
                let row = if let Some(saved) = index.get(id.as_str()) {
                    check_source(record, &source(saved)?)?;
                    let mut row = (*saved).clone();
                    row.body["record"] = record.value().clone();
                    row
                } else {
                    // A guarded label can answer a live workspace wait before its
                    // first collection import. The handler's lease and its store
                    // claim protect that pending request; importing it now would
                    // expose a second claim for the same start.
                    if record.value()["operation"] == "compute-workspace"
                        && record.value()["state"] == "adjudicated"
                        && record.value()["effect"]["state"] == "pending"
                        && self.try_publication_activity(record.id(), false)?.is_none()
                    {
                        continue;
                    }
                    imported(record, &self.loop_name)?
                };
                if !only_pending || row.state.pending() {
                    doors.push(row);
                }
            }
        }
        Ok(doors)
    }

    /// Execute one common collection command through the configured private helper.
    ///
    /// # Errors
    /// Refuses invalid custody, inputs, helper replies, mode preflight or a changed
    /// preimage. A published batch's subsequent maintenance failure is reported
    /// separately and never represented as an uncommitted request batch.
    pub fn collection_command(
        &self,
        action: &str,
        document: Option<&Value>,
        id: Option<&str>,
        pending: bool,
    ) -> Result<Value, LaneError> {
        self.collection_command_with_read(action, document, id, pending, None, |result, _| {
            Ok(result)
        })
    }

    #[allow(clippy::too_many_lines)]
    pub(crate) fn collection_command_with_read(
        &self,
        action: &str,
        document: Option<&Value>,
        id: Option<&str>,
        pending: bool,
        state: Option<&str>,
        render: impl FnOnce(Value, (Vec<RequestRecord>, Value, bool)) -> Result<Value, LaneError>,
    ) -> Result<Value, LaneError> {
        let changing = !matches!(action, "status" | "list");
        let mut initial = None;
        let guard = if changing {
            Some(self.write_lock(lock_path(action))?)
        } else {
            if read_leaf(self.state_dir(), super::LOCK_FILE, self.owner, 4096)?.is_none() {
                initial = Some(self.list_with_status()?);
            }
            if read_leaf(self.state_dir(), super::LOCK_FILE, self.owner, 4096)?.is_none() {
                None
            } else {
                Some(self.lock(false)?)
            }
        };
        if let Some(id) = id {
            super::hold::request(id);
        }
        let client = self.bound_client()?.map_or_else(Client::configured, Ok)?;
        let collection = self.channel_owner_read(&client)?;
        let runs = guard
            .as_ref()
            .map(|_| self.all_runs_with_collection(None, Some(&collection)))
            .transpose()?;
        let mut doors = runs
            .as_ref()
            .map(|runs| {
                self.channel_doors(&collection, runs, !changing && pending && action == "list")
            })
            .transpose()?
            .unwrap_or_default();
        let addressed = addressed_ids(id, document);
        if changing {
            doors = selected_command_doors(&collection, doors, &addressed);
        }
        let now = request_core::now_ns().map_err(core)?;
        let mut input = envelope(&doors, document, id, pending, now);
        if !changing {
            let result = client.call(
                "--owner-query",
                action,
                &self.loop_name,
                Some(&json!({"envelope":input,"state":state})),
            )?;
            let snapshot = runs.map_or_else(
                || {
                    initial.ok_or_else(|| {
                        problem(
                            "requests-record-refusal",
                            "request lock changed during read",
                        )
                    })
                },
                |runs| self.list_with_status_from_runs(&runs),
            )?;
            drop(guard);
            return render(result, snapshot);
        }
        let mut ids = doors
            .iter()
            .map(|row| row.id.clone())
            .collect::<std::collections::BTreeSet<_>>();
        ids.extend(addressed);
        let preimages = ids
            .iter()
            .map(|id| json!({"id":id,"token":null}))
            .collect::<Vec<_>>();
        // The owner command's purpose declares its allowed kinds. Rows found
        // in one answer cannot grant a wider scope or remove a kind that the
        // command may address on this invocation.
        let scope_kinds = match action {
            "triage" | "review" | "adjudicate" => kinds()
                .iter()
                .map(|kind| kind.name.to_owned())
                .collect::<std::collections::BTreeSet<_>>(),
            _ => return Err(core("unsupported changing owner command")),
        };
        input = json!({
            "schema":1,
            "scope":{"kinds":scope_kinds,"operations":[action]},
            "preimages":preimages,
            "records":doors,"document":document,"id":id,"pending":pending,
            "now_ns":now,"publication":null
        });
        let preview = client.call(
            "--owner-scoped-preview",
            action,
            &self.loop_name,
            Some(&input),
        )?;
        let saved_tokens = preview["before_tokens"]
            .as_array()
            .ok_or_else(|| core("scoped preview tokens absent"))?;
        if saved_tokens.len() != preimages.len()
            || saved_tokens
                .iter()
                .zip(&preimages)
                .any(|(saved, expected)| saved["id"] != expected["id"])
        {
            return Err(core("scoped preview preimages differ"));
        }
        input["preimages"] = Value::Array(
            saved_tokens
                .iter()
                .map(|saved| json!({"id":saved["id"],"token":saved["token"]}))
                .collect(),
        );
        let before = decode(json!({
            "schema":1,"revision":preview["revision"],"requests":preview["before_rows"]
        }))?;
        let mut next = before.clone();
        let preview_rows = preview["rows"]
            .as_array()
            .ok_or_else(|| core("scoped preview rows absent"))?;
        for answer in preview_rows {
            let row: Request = serde_json::from_value(answer["record"].clone()).map_err(core)?;
            if let Some(saved) = next.requests.iter_mut().find(|saved| saved.id == row.id) {
                *saved = row;
            } else {
                next.requests.push(row);
            }
        }
        next.revision = preview["revision"]
            .as_u64()
            .ok_or_else(|| core("scoped revision absent"))?;
        let at = request_core::utc_time(now);
        let changed = project_changes(&before, &mut next, &at)?;
        self.preflight_correction_modes(&changed)?;
        let prior_index = if changed.is_empty() {
            Value::Null
        } else {
            self.learned_for_write_locked().unwrap_or_else(|error| {
                json!({"unavailable":true,"reason":format!("index rebuild refused: {}", error.kind)})
            })
        };
        if !changed.is_empty() {
            self.write_learned(
                &json!({"unavailable":true,"reason":"common request publication pending"}),
            )?;
        }
        // Bind before publication, so a restarted service can never miss a
        // committed label merely because the process died after the helper.
        if self.bound_client()?.is_none() {
            replace_leaf(
                self.state_dir(),
                BINDING,
                &serde_json::to_vec(&client.value(&self.loop_name)).map_err(core)?,
                self.owner,
                4096,
            )?;
        }
        let projected = next
            .requests
            .iter()
            .filter(|row| {
                row.kind.starts_with("door-")
                    && before
                        .requests
                        .iter()
                        .find(|saved| saved.id == row.id)
                        .is_some_and(|saved| saved.body != row.body)
            })
            .collect::<Vec<_>>();
        if !projected.is_empty() {
            input["publication"] = serde_json::to_value(&projected).map_err(core)?;
        }
        if let Some(key) = self.channel_view_key() {
            super::view::replace(key, None);
        }
        let committed = client.call(
            "--owner-scoped-commit",
            action,
            &self.loop_name,
            Some(&input),
        );
        let committed = match committed {
            Ok(committed) => committed,
            Err(error) if error.kind == "requests-commit-uncertain" => {
                // A failed post-publication sync can still leave the batch durable.
                // Observe the named rows, then report uncertainty without a retry.
                let observed = client.call(
                    "--owner-rows",
                    "",
                    &self.loop_name,
                    Some(&json!({"schema":1,"ids":ids})),
                );
                let detail = match observed {
                    Ok(reply) => match uncertain_named_observation(
                        input["preimages"]
                            .as_array()
                            .ok_or_else(|| core("scoped preimages absent"))?,
                        preview_rows,
                        &next,
                        &reply,
                    ) {
                        Ok(observation) => format!(
                            "{}; reread {} named rows: {observation}; inspect durable state before retry",
                            error.detail,
                            reply["rows"].as_array().map_or(0, Vec::len)
                        ),
                        Err(read_error) => format!(
                            "{}; named-row reread could not be compared: {}; inspect durable state before retry",
                            error.detail, read_error.detail
                        ),
                    },
                    Err(read_error) => format!(
                        "{}; named-row reread failed: {}; inspect durable state before retry",
                        error.detail, read_error.detail
                    ),
                };
                return Err(LaneError::operation("requests-commit-uncertain", detail));
            }
            Err(error) => return Err(error),
        };
        let committed_rows = committed["rows"]
            .as_array()
            .ok_or_else(|| core("scoped commit rows absent"))?;
        let mut expected = preview_rows
            .iter()
            .filter_map(|row| row["id"].as_str())
            .map(str::to_owned)
            .collect::<std::collections::BTreeSet<_>>();
        expected.extend(projected.iter().map(|row| row.id.clone()));
        let mut actual = std::collections::BTreeSet::new();
        for answer in committed_rows {
            let id = answer["id"]
                .as_str()
                .ok_or_else(|| core("scoped commit identity absent"))?;
            let candidate = next
                .requests
                .iter()
                .find(|row| row.id == id)
                .ok_or_else(|| core("scoped commit row differs"))?;
            if answer["record"] != serde_json::to_value(candidate).map_err(core)?
                || !actual.insert(id.to_owned())
            {
                return Err(core("scoped commit row differs"));
            }
        }
        if committed["result"] != preview["result"] || actual != expected {
            return Err(core(
                "committed helper reply differs; inspect durable state before retry",
            ));
        }
        next.revision = committed["revision"]
            .as_u64()
            .ok_or_else(|| core("scoped commit revision absent"))?;
        // A scoped answer contains only named rows. It must not become the
        // next hold's collection view, which would hide unrelated live rows.
        if let Some(key) = self.channel_view_key() {
            super::view::replace(key, None);
        }
        #[cfg(test)]
        view_tests::after_commit(self);
        self.channel_mirror_report(&next);
        if !changed.is_empty() {
            self.channel_maintenance(&changed, prior_index, &before);
        }
        self.channel_complete_departed(&client);
        if matches!(action, "review" | "adjudicate") {
            let id = committed["result"]["id"]
                .as_str()
                .ok_or_else(|| core("committed result id absent"))?;
            return serde_json::to_value(
                next.requests
                    .iter()
                    .find(|row| row.id == id)
                    .ok_or_else(|| core("committed result absent"))?,
            )
            .map_err(core);
        }
        Ok(committed["result"].clone())
    }

    fn channel_complete_departed(&self, client: &Client) {
        let pending = client
            .call("--owner-pending", "", &self.loop_name, None)
            .and_then(|answer| {
                let rows = answer["rows"]
                    .as_array()
                    .ok_or_else(|| core("pending helper rows absent"))?;
                decode(json!({
                    "schema":1,"revision":answer["revision"],
                    "requests":rows.iter().map(|row| row["record"].clone()).collect::<Vec<_>>()
                }))
            });
        let collection = match pending {
            Ok(collection) => collection,
            Err(error) => {
                use std::io::Write as _;
                let _reported = writeln!(
                    std::io::stderr().lock(),
                    "requests committed; departed waiter selection: {}",
                    error.line()
                );
                return;
            }
        };
        for row in &collection.requests {
            if departed_door_waiter(row)
                && let Err(error) = self.channel_service_locked(
                    client,
                    "claim",
                    &json!({"schema":1,"id":row.id,"claim":format!("departed:{}", row.id)}),
                    None,
                    None,
                )
            {
                use std::io::Write as _;
                let _reported = writeln!(
                    std::io::stderr().lock(),
                    "requests committed; departed waiter completion: {}",
                    error.line()
                );
            }
        }
    }

    fn channel_maintenance(
        &self,
        changed: &[RequestRecord],
        mut index: Value,
        before: &Collection,
    ) {
        use std::io::Write as _;
        for record in changed {
            let prior = before
                .requests
                .iter()
                .find(|row| row.id == common_id(&self.loop_name, record.id()));
            Self::index_judgement(
                &mut index,
                record.value(),
                prior.map(|row| &row.body["record"]),
            );
        }
        if let Err(error) = self.write_learned(&index) {
            let _reported = writeln!(
                std::io::stderr().lock(),
                "requests committed; learned index: {}",
                error.line()
            );
        }
        let reports = self.apply_corrections_locked(changed, &super::now_nanos().to_string());
        for report in reports {
            let _reported = writeln!(
                std::io::stderr().lock(),
                "requests committed; mode correction: {report}"
            );
        }
    }

    fn channel_mirror_report(&self, collection: &Collection) {
        use std::io::Write as _;
        if let Err(error) = self.channel_mirror(collection) {
            let _reported = writeln!(
                std::io::stderr().lock(),
                "requests committed; custody projection: {}",
                error.line()
            );
        }
    }

    fn channel_mirror(&self, collection: &Collection) -> Result<(), LaneError> {
        let _phase = super::hold::phase(super::hold::Phase::Mirror);
        let runs = collection
            .requests
            .iter()
            .filter(|row| row.kind.starts_with("door-"))
            .map(|row| row.run.as_str())
            .collect::<std::collections::BTreeSet<_>>();
        for run in runs {
            // Retired custody is immutable; its common record remains available.
            match nix::sys::stat::fstatat(
                &self.runs,
                format!(".launch-{run}").as_str(),
                nix::fcntl::AtFlags::AT_SYMLINK_NOFOLLOW,
            ) {
                Err(nix::errno::Errno::ENOENT) => continue,
                Err(error) => return Err(core(error)),
                Ok(_) => {}
            }
            let custody = self.custody(run)?;
            let (old, revision, rows) = self.read_run_with_channel(run, Some(collection))?;
            let projected = super::encode_run(run, revision, &rows)?;
            if old.as_deref() == Some(projected.as_slice()) {
                continue;
            }
            let next = super::encode_run(
                run,
                revision
                    .checked_add(1)
                    .ok_or_else(|| core("run revision exhausted"))?,
                &rows,
            )?;
            replace_leaf(
                &custody,
                super::RUN_FILE,
                &next,
                self.owner,
                super::MAX_RUN_BYTES,
            )?;
        }
        Ok(())
    }

    fn service_after_conflict(
        &self,
        client: &Client,
        id: &str,
        action: &str,
        document: &Value,
        record: Option<&RequestRecord>,
        error: LaneError,
    ) -> Result<Value, LaneError> {
        if !matches!(
            error.kind,
            "requests-conflict" | "requests-commit-uncertain"
        ) {
            return Err(error);
        }
        // A stale token does not establish that a service action did not run.
        let Some((current, _)) = self.channel_named(client, id)? else {
            return Err(error);
        };
        let body_agrees = record.is_none_or(|record| &current.body["record"] == record.value());
        let applied = match action {
            "claim" => current.service_claim.as_deref() == document["claim"].as_str(),
            "complete" => {
                current.service_claim.as_deref() == document["claim"].as_str()
                    && current.service_result.as_ref() == document.get("result")
                    && body_agrees
            }
            "withdraw" => current.waiter_gone && body_agrees,
            _ => false,
        };
        if !applied {
            return Err(error);
        }
        self.channel_mirror_report(&Collection {
            schema: 1,
            revision: 0,
            requests: vec![current],
        });
        Ok(match action {
            "claim" => json!({"claimed":false}),
            "complete" => json!({"completed":true}),
            "withdraw" => json!({"waiter_gone":true}),
            _ => Value::Null,
        })
    }

    fn channel_service_locked(
        &self,
        client: &Client,
        action: &str,
        document: &Value,
        record: Option<&RequestRecord>,
        named: Option<(&Request, &str)>,
    ) -> Result<Value, LaneError> {
        let id = document["id"]
            .as_str()
            .ok_or_else(|| core("service document id absent"))?;
        let owned;
        let (saved, token) = if let Some((row, token)) = named {
            (row, token)
        } else {
            owned = self
                .channel_named(client, id)?
                .ok_or_else(|| core("service request disappeared"))?;
            (&owned.0, owned.1.as_str())
        };
        let mut input = json!({
            "schema":1,
            "scope":{"kinds":["door-before-effect"],"operations":[action]},
            "preimages":[{"id":id,"token":token}],
            "records":[],"document":document,"id":null,"pending":false,
            "now_ns":request_core::now_ns().map_err(core)?,"publication":null
        });
        let preview = client.call(
            "--owner-scoped-preview",
            action,
            &self.loop_name,
            Some(&input),
        );
        let preview = match preview {
            Ok(preview) => preview,
            Err(error) => {
                return self.service_after_conflict(client, id, action, document, record, error);
            }
        };
        let candidate = if preview["rows"]
            .as_array()
            .is_some_and(|rows| !rows.is_empty())
        {
            preview["rows"][0]["record"].clone()
        } else {
            serde_json::to_value(saved).map_err(core)?
        };
        let mut next = decode(json!({
            "schema":1,"revision":preview["revision"],"requests":[candidate]
        }))?;
        if let Some(record) = record {
            let row = next
                .requests
                .first_mut()
                .ok_or_else(|| core("service request disappeared"))?;
            check_source(record, &source(row)?)?;
            row.body["record"] = record.value().clone();
            input["publication"] = json!([row]);
        }
        next.validate(&kinds()).map_err(core)?;
        let candidate = serde_json::to_value(
            next.requests
                .first()
                .ok_or_else(|| core("service request disappeared"))?,
        )
        .map_err(core)?;
        #[cfg(test)]
        view_tests::capture_service_before(&preview, &next, &input);
        #[cfg(test)]
        view_tests::before_owner_commit(&mut input);
        if let Some(key) = self.channel_view_key() {
            super::view::replace(key, None);
        }
        let committed = client.call(
            "--owner-scoped-commit",
            action,
            &self.loop_name,
            Some(&input),
        );
        let committed = match committed {
            Ok(committed) => committed,
            Err(error) => {
                return self.service_after_conflict(client, id, action, document, record, error);
            }
        };
        #[cfg(test)]
        let mut committed = committed;
        #[cfg(test)]
        view_tests::after_reply(&mut committed);
        #[cfg(test)]
        view_tests::capture_service_boundaries(&preview, &next, &input, &committed);
        if committed["result"] != preview["result"]
            || (committed["rows"]
                .as_array()
                .is_some_and(|rows| !rows.is_empty())
                && committed["rows"][0]["record"] != candidate)
        {
            return Err(core("service publication reply differs"));
        }
        self.channel_mirror_report(&next);
        Ok(committed["result"].clone())
    }

    /// Claim an admitted common door effect once before execution.
    ///
    /// # Errors
    /// Refuses a conflicting claim, changed source or unavailable helper.
    pub fn claim_request(&self, source_id: &str) -> Result<bool, LaneError> {
        let _lock = self.write_lock("claim_request")?;
        self.claim_request_locked(source_id)
    }

    pub(super) fn claim_request_locked(&self, source_id: &str) -> Result<bool, LaneError> {
        super::hold::request(source_id);
        let Some(client) = self.bound_client()? else {
            return Ok(true);
        };
        let id = common_id(&self.loop_name, source_id);
        let Some((row, token)) = self.channel_named(&client, &id)? else {
            return Ok(true);
        };
        let result = self.channel_service_locked(
            &client,
            "claim",
            &json!({"schema":1,"id":id,"claim":format!("door:{source_id}")}),
            None,
            Some((&row, &token)),
        )?;
        result["claimed"]
            .as_bool()
            .ok_or_else(|| core("service claim reply absent"))
    }

    pub(super) fn channel_record_effect(
        &self,
        source_id: &str,
        effect: &Value,
    ) -> Result<Option<RequestRecord>, LaneError> {
        let Some(client) = self.bound_client()? else {
            return Ok(None);
        };
        let id = common_id(&self.loop_name, source_id);
        let Some((row, token)) = self.channel_named(&client, &id)? else {
            return Ok(None);
        };
        if row.kind != "door-before-effect" {
            return Ok(None);
        }
        let selected = Collection {
            schema: 1,
            revision: 0,
            requests: vec![row.clone()],
        };
        let mut record = self
            .read_run_with_channel(&row.run, Some(&selected))?
            .2
            .into_iter()
            .find(|record| record.id() == source_id)
            .ok_or_else(|| core("effect source absent"))?;
        match completion_disposition(
            row.state == State::Completed,
            same_execution_effect(&record.value()["effect"], effect),
        ) {
            CompletionDisposition::IdenticalRetry => return Ok(Some(record)),
            CompletionDisposition::Conflict => return Err(core("conflicting completed effect")),
            CompletionDisposition::Publish => {}
        }
        record.record_effect(effect.clone())?;
        let (action, document) = if row.service_claim.is_none() {
            if !matches!(
                effect["reason"].as_str(),
                Some(
                    "door-disconnect-refusal"
                        | "door-request-deadline"
                        | "door-abandoned"
                        | "door-handler-ended"
                        | "door-handler-panicked"
                )
            ) {
                return Err(core("unjudged effect is not a waiter refusal"));
            }
            ("withdraw", json!({"schema":1,"id":id}))
        } else {
            let claim = row
                .service_claim
                .as_ref()
                .ok_or_else(|| core("effect has no durable service claim"))?;
            (
                "complete",
                json!({"schema":1,"id":id,"claim":claim,"result":effect}),
            )
        };
        self.channel_service_locked(
            &client,
            action,
            &document,
            Some(&record),
            Some((&row, &token)),
        )?;
        if action == "withdraw" && row.state == State::ServicePending {
            self.channel_service_locked(
                &client,
                "claim",
                &json!({"schema":1,"id":id,"claim":format!("departed:{id}")}),
                None,
                None,
            )?;
        }
        Ok(Some(record))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ´test:unit:uncertain-commit-reread-distinguishes-preimage-preview-and-submission´
    #[test]
    fn uncertain_commit_reread_distinguishes_preimage_preview_and_submission() {
        let before = Request::filed(
            "a".repeat(64),
            "door-before-effect".to_owned(),
            json!({"source_id":"run:one","record":{"id":"run:one"}}),
            "worker".to_owned(),
            "run".to_owned(),
            1,
        );
        let mut after = before.clone();
        after.state = State::Marked;
        let intended = Collection {
            schema: 1,
            revision: 2,
            requests: vec![after.clone()],
        };
        let preimages = vec![json!({"id":before.id,"token":"before"})];
        let preview = vec![json!({"id":after.id,"token":"preview"})];
        let observed = |token: &str, record: &Request| json!({"rows":[{"id":record.id,"token":token,"record":record}]});
        assert!(
            uncertain_named_observation(
                &preimages,
                &preview,
                &intended,
                &observed("before", &before)
            )
            .expect("preimage")
            .contains("submitted result is not observed")
        );
        assert!(
            uncertain_named_observation(
                &preimages,
                &preview,
                &intended,
                &observed("preview", &after)
            )
            .expect("submitted")
            .contains("match the submitted result")
        );
        assert!(
            uncertain_named_observation(
                &preimages,
                &preview,
                &intended,
                &observed("other", &before)
            )
            .expect("mixed")
            .contains("mixed or changed")
        );
        let mut projected = after.clone();
        projected.body["record"]["projected"] = json!(true);
        let projected_intent = Collection {
            schema: 1,
            revision: 2,
            requests: vec![projected],
        };
        assert!(
            uncertain_named_observation(
                &preimages,
                &preview,
                &projected_intent,
                &observed("preview", &after)
            )
            .expect("preview before projection")
            .contains("not the projected result")
        );
        let unchanged = Collection {
            schema: 1,
            revision: 2,
            requests: vec![before.clone()],
        };
        assert!(
            uncertain_named_observation(&preimages, &[], &unchanged, &observed("before", &before))
                .expect("indistinguishable")
                .contains("indistinguishable")
        );
    }

    /// ´test:unit:departed-sweep-selects-door-waiters-only´
    #[test]
    fn departed_sweep_selects_door_waiters_only() {
        let mut door = Request::filed(
            "a".repeat(64),
            "door-before-effect".to_owned(),
            json!({"source_id":"run:one","record":{"id":"run:one"}}),
            "worker".to_owned(),
            "run".to_owned(),
            1,
        );
        door.waiter_gone = true;
        door.state = State::ServicePending;
        let mut gateway = door.clone();
        gateway.id = "b".repeat(64);
        gateway.kind = "gateway-proposal".to_owned();
        let pending = Collection {
            schema: 1,
            revision: 1,
            requests: vec![door.clone(), gateway],
        };
        let selected = pending
            .requests
            .iter()
            .filter(|row| departed_door_waiter(row))
            .map(|row| row.id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(selected, vec![door.id.as_str()]);
    }

    /// ´test:unit:changing-command-selects-addressed-and-republished-doors´
    #[test]
    fn changing_command_selects_addressed_and_republished_doors() {
        let rows = (0..4097)
            .map(|number| {
                Request::filed(
                    format!("{number:064x}"),
                    "door-before-effect".to_owned(),
                    json!({"source_id":format!("run:{number}"),"record":{"id":format!("run:{number}")}}),
                    "worker".to_owned(),
                    "run".to_owned(),
                    number,
                )
            })
            .collect::<Vec<_>>();
        let saved = Collection {
            schema: 1,
            revision: 1,
            requests: rows.clone(),
        };
        let mut current = rows;
        current[4096].body["record"]["changed"] = json!(true);
        let addressed = BTreeSet::from([current[1].id.clone()]);
        let selected = selected_command_doors(&saved, current, &addressed);
        assert_eq!(selected.len(), 2);
        assert_eq!(
            selected[0].id,
            addressed.first().expect("addressed id").as_str()
        );
        assert_eq!(selected[1].id, format!("{:064x}", 4096));
    }

    fn linear_project_changes(
        before: &Collection,
        next: &mut Collection,
        at: &str,
    ) -> Result<Vec<RequestRecord>, LaneError> {
        let mut changed = Vec::new();
        for row in &mut next.requests {
            if row.kind.starts_with("door-") {
                let old = before
                    .requests
                    .iter()
                    .find(|old| old.id == row.id)
                    .ok_or_else(|| core("preview source disappeared"))?;
                if old != row {
                    let record = project(&source(old)?, row, at)?;
                    row.body["record"] = record.value().clone();
                    if old.decision != row.decision {
                        changed.push(record);
                    }
                }
            }
        }
        next.validate(&kinds()).map_err(core)?;
        Ok(changed)
    }

    /// ´test:unit:channel-index-projects-shuffled-collections-identically´
    #[test]
    fn channel_index_projects_shuffled_collections_identically() {
        for seed in 0..32 {
            let rows = (1..9)
                .map(|n| {
                    imported(
                        &crate::requests::tests::waiting(
                            "R",
                            &format!("{n:08x}"),
                            3000,
                            crate::requests::Mode::Audit,
                        ),
                        "alpha",
                    )
                    .unwrap()
                })
                .collect();
            let mut before = Collection {
                schema: 1,
                revision: 1,
                requests: rows,
            };
            before.requests.rotate_left(seed % 8);
            if seed % 2 == 1 {
                before.requests.reverse();
            }
            before.validate(&kinds()).unwrap();
            for variant in 0..4 {
                let mut next = before.clone();
                for row in next.requests.iter_mut().take(4) {
                    row.state = State::ServicePending;
                    row.decision_state = Some(State::TriageDecided);
                    row.decision = Some(Decision {
                        answer: json!({"outcome":"allow"}),
                        reason: "fixture".into(),
                    });
                }
                next.requests.rotate_left((seed + 3) % 8);
                if variant == 1 {
                    next.requests[2].id = "f".repeat(64);
                }
                if variant == 2 {
                    next.requests[3].body["record"]["worker_uid"] = json!(3001);
                }
                if variant == 3 {
                    next.requests[0].state = State::Marked;
                    next.requests[0].decision = None;
                    next.requests[0].decision_state = None;
                }
                next.validate(&kinds()).unwrap();
                let mut expected = next.clone();
                let encode = |result: Result<Vec<RequestRecord>, LaneError>| {
                    result
                        .map(|rows| {
                            rows.into_iter()
                                .map(RequestRecord::into_value)
                                .collect::<Vec<_>>()
                        })
                        .map_err(|e| (e.kind, e.detail))
                };
                assert_eq!(
                    encode(project_changes(&before, &mut next, "2")),
                    encode(linear_project_changes(&before, &mut expected, "2")),
                    "{seed}/{variant}"
                );
                assert_eq!(
                    serde_json::to_vec(&next).unwrap(),
                    serde_json::to_vec(&expected).unwrap()
                );
            }
        }
    }

    /// ´test:unit:channel-projection-hoist-preserves-records-and-first-match´
    #[test]
    fn channel_projection_hoist_preserves_records_and_first_match() {
        use crate::requests::{Mode, tests::waiting};
        let fixture = super::super::tests::Fixture::new();
        let store = fixture.store();
        for count in [0, 1, 17, super::super::MAX_RUNS] {
            let mut records: Vec<_> = (0..count.max(1))
                .map(|n| waiting(&format!("N{n}"), "1a", 3000, Mode::Audit))
                .collect();
            // Repeated inputs must each be projected, without a cache between them.
            records.push(records[0].clone());
            let mut collection = Collection::default();
            for record in records.iter().take(count).rev() {
                let mut row = imported(record, "alpha").expect("common record");
                row.state = State::Marked;
                collection.requests.push(row);
            }
            for selected in [None, Some(&collection)] {
                assert_projection_equivalent(&store, &records, selected);
            }
            assert_doors_equivalent(&store, &records, &collection);
            if count != 0 {
                let mut actual = records.clone();
                store
                    .channel_project(&mut actual, Some(&collection))
                    .unwrap();
                assert_eq!(actual[0].value()["state"], "marked", "late match {count}");
                // Duplicate common IDs cannot pass collection admission. At this
                // internal seam, distinguish first-match from last-match lookup.
                let duplicate = imported(&records[0], "alpha").unwrap();
                collection.requests.push(duplicate);
                assert_projection_equivalent(&store, &records, Some(&collection));
                assert_doors_equivalent(&store, &records, &collection);
                collection.requests.reverse();
                assert_projection_equivalent(&store, &records, Some(&collection));
                assert_doors_equivalent(&store, &records, &collection);
                let mut reversed = records.clone();
                store
                    .channel_project(&mut reversed, Some(&collection))
                    .unwrap();
                assert_eq!(
                    reversed[0].value(),
                    records[0].value(),
                    "first match {count}"
                );
            }
        }
    }

    fn assert_doors_equivalent(store: &Store, records: &[RequestRecord], collection: &Collection) {
        let runs = vec![("R".to_owned(), 1, records.to_vec())];
        for only_pending in [false, true] {
            let mut expected = Vec::new();
            for record in records {
                let id = common_id(&store.loop_name, record.id());
                let row = collection
                    .requests
                    .iter()
                    .find(|row| row.id == id)
                    .map_or_else(
                        || imported(record, &store.loop_name).expect("imported row"),
                        |saved| {
                            check_source(record, &source(saved).expect("source"))
                                .expect("unchanged source");
                            let mut row = saved.clone();
                            row.body["record"] = record.value().clone();
                            row
                        },
                    );
                if !only_pending || row.state.pending() {
                    expected.push(row);
                }
            }
            let actual = store
                .channel_doors(collection, &runs, only_pending)
                .expect("indexed door rows");
            assert_eq!(
                serde_json::to_vec(&actual).expect("actual bytes"),
                serde_json::to_vec(&expected).expect("linear bytes"),
                "complete preview door bytes, pending={only_pending}"
            );
        }
    }

    fn assert_projection_equivalent(
        store: &Store,
        records: &[RequestRecord],
        collection: Option<&Collection>,
    ) {
        let mut before = records.to_vec();
        if let Some(collection) = collection {
            for record in &mut before {
                if let Some(row) = collection
                    .requests
                    .iter()
                    .find(|row| row.id == common_id(&store.loop_name, record.id()))
                {
                    *record = project(record, row, "unrecorded").expect("old projection");
                }
            }
        }
        let mut after = records.to_vec();
        store
            .channel_project(&mut after, collection)
            .expect("new projection");
        let bytes = |rows: &[RequestRecord]| {
            serde_json::to_vec(&rows.iter().map(RequestRecord::value).collect::<Vec<_>>()).unwrap()
        };
        assert_eq!(
            bytes(&before),
            bytes(&after),
            "complete projected record bytes"
        );
    }

    /// ´test:unit:base-agent-outcomes-decode-through-run-and-door-body´
    #[test]
    fn base_agent_outcomes_decode_through_run_and_door_body() {
        // Spell the deployed release's record, without current constructors or apply.
        let setting = json!({"mode":"audit","floor":"audit","setter":"owner",
            "evidence":"first setting from row","set_at":"1","revision":1,"citations":[]});
        let base = json!({
            "schema":4,"id":"R:1a","loop":"alpha","run":"R","worker_uid":3000,
            "class":"git","shape_key":"git:upload","operation":"git-upload",
            "mirror_ref":"refs/heads/lane/alpha","mode":"audit","floor":"audit",
            "class_setting":setting,"loop_setting":setting,
            "would_do":{"decision":"refer","reason":"door-agent-failure"},
            "effect":{"state":"pending","reason":null,"exit_status":null,"ref_check":null,
                "stdin_bytes":0,"bound":16_777_216,"output_bytes":0,"stdout_bytes":0,
                "stderr_bytes":0,"queue_wall_seconds":null,"mediation_wall_seconds":0.0,
                "compute_wall_seconds":0.0},
            "state":"waiting","mark_reason":null,"review":null,"label":null,"filed_at":"1",
            "decision_tier":"agent","would_do_source":"agent","matched_rule":null,
            "agent_verdict":"refer","agent_scope":"estate","agent_reason":"door-agent-failure",
            "agent_model":null,"agent_configured_model":"configured-model","agent_wall_ms":10,
            "agent_status":"failure","rubric_digest":null,"agent_runner_exit":{"code":1},
            "agent_runner_stderr_tail":"WARNING: proceeding\nError loading config.toml\n"
        });
        for status in ["failure", "verdict"] {
            let mut record = base.clone();
            if status == "verdict" {
                record["agent_status"] = json!(status);
                record["agent_runner_exit"] = json!({"code":0});
                record
                    .as_object_mut()
                    .expect("record")
                    .remove("agent_runner_stderr_tail");
            }
            assert_eq!(
                RequestRecord::decode(record.clone())
                    .expect_err("historical record")
                    .kind,
                "requests-rewrite-required"
            );
            record["schema"] = json!(6);
            record["agent_observations"] = Value::Null;
            record["effect"]["ending"] = crate::requests::unobserved_ending();
            let bytes = serde_json::to_vec(&json!({"schema":1,"run":"R","revision":1,
                "requests":[record]}))
            .expect("base run");
            let (revision, records) =
                super::super::decode_run(Some(&bytes), "R").expect("base run decodes");
            assert_eq!(revision, 1);
            assert_eq!(records.len(), 1);
            assert_eq!(records[0].value(), &record);
            assert!(
                records[0].value().get("agent_runner_first_line").is_none(),
                "unrecorded, not empty"
            );
            let mut body = json!({"source_id":"R:1a","record":record});
            assert!(door_body(&body), "base channel body decodes");
            body["record"]["agent_runner_first_line"] = Value::Null;
            assert!(!door_body(&body), "malformed present field still refuses");
        }
    }
}
