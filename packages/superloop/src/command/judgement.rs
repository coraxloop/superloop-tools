//! Apply trusted snapshot observations to the common command rules.

use super::*;
use execute_command::policy::DoorMode;
use execute_command::request::{LearnedGroup, MatchEvaluation, MatchKey, Verdict};
use execute_command::snapshot::{PolicySnapshot, SelectedLearned, SelectedPolicy};

use super::policy::objects::{PolicyObjects, PolicySelectionRefusal};

/// A selected judgement retains the exact admitted snapshot identity.
#[allow(dead_code)] // The schema-two handoff is staged before production dispatch.
#[derive(Debug)]
pub(super) struct JudgedPolicy {
    pub verdict: Verdict,
    pub snapshot_sha256: String,
}

/// Selection refusals cross the handoff without losing their typed custody cause.
#[allow(dead_code)] // The schema-two handoff is staged before production dispatch.
#[derive(Debug)]
pub(super) enum HandoffError {
    Selection(PolicySelectionRefusal),
    Judgement(Error),
}

pub(super) fn key(request: &Request) -> Result<MatchKey, Error> {
    Ok(MatchKey {
        class: text("command")?,
        operation: text("execute")?,
        shape_key: text(&digest(request.command())?)?,
    })
}

fn mode(policy: &PolicyObservations<'_>, class: &str) -> Result<DoorMode, Error> {
    let parse = |value: Option<&str>| {
        DoorMode::from_record(value)
            .map_err(|error| Error::named(error.0, "republish the owner's mode settings"))
    };
    let floor = parse(policy.registry.value["floor"].as_str())?;
    let ledger = &policy.modes.value["ledger"];
    let current = |settings: &Value| -> Result<DoorMode, Error> {
        match settings.as_array().and_then(|settings| settings.last()) {
            Some(setting) => parse(setting["mode"].as_str()),
            None => execute_command::policy::initial_setting(None, floor)
                .map_err(|error| {
                    Error::named(error.0, "derive absent settings from the registered floor")
                })?
                .map(|setting| setting.mode)
                .ok_or_else(Error::shape),
        }
    };
    let classes = ledger["classes"].as_array().ok_or_else(Error::shape)?;
    let class_settings = classes
        .iter()
        .find(|row| row["class"] == class)
        .map_or(&Value::Null, |row| &row["settings"]);
    Ok(execute_command::policy::effective_mode(
        current(class_settings)?,
        current(&ledger["loop_settings"])?,
        floor,
        policy.modes.value["effective"][class]["correction_pending"] == true,
    ))
}

pub(super) fn judge(policy: &PolicySnapshot, request: &Request) -> Result<Verdict, Error> {
    let key = key(request)?;
    let view = PolicyObservations::legacy(policy);
    judge_observed(&view, request, &key, || {
        let key_text = json!([
            key.class.as_str(),
            key.operation.as_str(),
            key.shape_key.as_str()
        ])
        .to_string();
        let group = &policy.learned.value["groups"][&key_text];
        if group.is_null() {
            Ok(SelectedLearned::<()>::Absent)
        } else {
            Ok(SelectedLearned::Checked(LearnedGroup {
                key: key.clone(),
                allow: group["allow"].as_u64().ok_or_else(Error::shape)?,
                refuse: group["refuse"].as_u64().ok_or_else(Error::shape)?,
                citations: serde_json::from_value(group["citations"].clone())
                    .map_err(|_| Error::shape())?,
            }))
        }
    })
}

/// Judge one selected observation without rebuilding the inline learned map.
#[allow(dead_code)] // The schema-two handoff is staged before production dispatch.
pub(super) fn judge_selected(
    reader: &PolicyObjects,
    request: &Request,
) -> Result<JudgedPolicy, HandoffError> {
    let key = key(request).map_err(HandoffError::Judgement)?;
    let SelectedPolicy {
        snapshot,
        snapshot_sha256,
        learned,
    } = reader
        .select_public(&key)
        .map_err(HandoffError::Selection)?;
    let view = PolicyObservations::selected(&snapshot);
    let verdict =
        judge_observed(&view, request, &key, || Ok(learned)).map_err(HandoffError::Judgement)?;
    Ok(JudgedPolicy {
        verdict,
        snapshot_sha256,
    })
}

pub(super) fn judge_observed<E>(
    policy: &PolicyObservations<'_>,
    request: &Request,
    key: &MatchKey,
    selected_learned: impl FnOnce() -> Result<SelectedLearned<E>, Error>,
) -> Result<Verdict, Error> {
    judge_observed_with(policy, request, key, selected_learned, || {
        super::agent::judge(policy, request, key.class.as_str())
    })
}

fn judge_observed_with<E>(
    policy: &PolicyObservations<'_>,
    request: &Request,
    key: &MatchKey,
    selected_learned: impl FnOnce() -> Result<SelectedLearned<E>, Error>,
    judge_agent: impl FnOnce() -> Result<Verdict, Error>,
) -> Result<Verdict, Error> {
    let selected = mode(policy, key.class.as_str())?;
    let hygiene = execute_command::checks::hygiene(
        request,
        &HygieneObservation::Shell {
            timeout_ms: None,
            declared_background: None,
        },
        "estate",
    )
    .map_err(|_| Error::shape())?;
    if let Some(verdict) = hygiene {
        return Ok(verdict);
    }
    let learned = selected_learned()?;
    let group = match &learned {
        SelectedLearned::Checked(group) => Some(group),
        SelectedLearned::Absent | SelectedLearned::Unavailable(_) => None,
    };
    let mut verdict = {
        match execute_command::checks::learned_exact_match(request, key, group)
            .map_err(|_| Error::shape())?
        {
            MatchEvaluation::Decided(verdict) => *verdict,
            MatchEvaluation::Undecided { .. } => judge_agent()?,
        }
    };
    let would_do = serde_json::to_value(verdict.judgement).map_err(|_| Error::shape())?;
    let mut evidence: Vec<Text> = serde_json::from_value(
        serde_json::to_value(&verdict.evidence).map_err(|_| Error::shape())?,
    )
    .map_err(|_| Error::shape())?;
    if matches!(learned, SelectedLearned::Unavailable(_)) {
        evidence.push(text("learned:unavailable")?);
    }
    evidence.push(text(&format!(
        "mode:{};would_do:{would_do}",
        selected.as_str()
    ))?);
    if selected == DoorMode::Audit && verdict.judgement != Judgement::Refer {
        let tier = verdict.tier;
        let correction = verdict.correction.take();
        verdict = referral(
            request.binding(),
            Scope::Loop,
            verdict.status,
            verdict.reason,
        );
        verdict.tier = tier;
        verdict.correction = correction;
        if let Some(escalation) = &mut verdict.escalation {
            escalation.requires_current_review = true;
        }
    } else if selected == DoorMode::Allow && verdict.scope.as_str() == "loop" {
        verdict.judgement = Judgement::Allow;
        verdict.correction = None;
        verdict.escalation = None;
    }
    verdict.evidence = evidence.try_into().map_err(|_| Error::shape())?;
    verdict.validate().map_err(|_| Error::shape())?;
    Ok(verdict)
}

#[cfg(test)]
mod tests {
    use super::*;
    use execute_command::snapshot::Source;

    fn request(command: &str) -> Request {
        Request::from_json(&serde_json::to_vec(&json!({
            "schema":1,
            "binding":{"request_id":"fixture-request","context_digest":"fixture-context"},
            "command":{"representation":"bytes","bytes":command.as_bytes()},
            "context":{"cwd":"/fixture","requester":"fixture","loop_id":"fixture","lane":null,"run":null,"purpose":"policy fixture","deadline_unix_ms":4_102_444_800_000_u64,"snapshot":"fixture","registration":"fixture","resources":[],"authority":"caller-loop","checks":[],"rubric":"caller cannot select this","mode":"allow","floor":"allow","policy":"caller cannot select this"},
            "implications":{"effects":[],"resources":[],"principals":[],"reversibility":"unknown","scope_uncertainty":"unresolved","evidence":[]}
        })).expect("fixture JSON")).expect("request shape")
    }

    fn source(value: Value) -> Source {
        Source::new("fixture-revision".into(), value).expect("source evidence")
    }

    /// ´claim:command:direct-argv-uses-general-command-key´
    /// ´test:unit:direct-judge-argv-uses-general-command-key´
    #[test]
    fn direct_judge_argv_uses_general_command_key() {
        for argv in [vec!["cargo", "test", "--locked"], vec!["make", "check"]] {
            let mut value = serde_json::to_value(request("fixture")).expect("request value");
            value["command"] = json!({"representation":"argv","argv":argv});
            let request = Request::from_json(&serde_json::to_vec(&value).expect("request JSON"))
                .expect("argv request");
            let key = key(&request).expect("direct key");
            assert_eq!(key.class.as_str(), "command");
            assert_eq!(key.operation.as_str(), "execute");
            assert_eq!(
                key.shape_key.as_str(),
                digest(request.command()).expect("command digest")
            );
        }
    }

    fn policy(floor: &str, request: &Request, learned: bool) -> PolicySnapshot {
        let key = key(request).expect("key");
        let index = json!([key.class, key.operation, key.shape_key]).to_string();
        PolicySnapshot {
            schema: 1,
            loop_name: "fixture".into(),
            loop_uid: 41001,
            written_at: "1".into(),
            door: true,
            registry: source(json!({"floor":floor})),
            modes: source(json!({"ledger":{"loop_settings":[],"classes":[]},"effective":{}})),
            learned: source(if learned {
                json!({"groups":{index:{"allow":1,"refuse":0,"citations":["reviewed-fixture"]}}})
            } else {
                json!({"groups":{}})
            }),
            rubric: source(json!({"agent":null})),
        }
    }

    /// ´claim:command:direct-borrowed-policy-view-matches-legacy-judgement´
    /// ´test:unit:direct-borrowed-policy-view-matches-legacy-judgement´
    #[test]
    fn direct_borrowed_policy_view_matches_legacy_judgement() {
        let fixture_request = request("printf fixture");
        let fixture_key = key(&fixture_request).expect("command key");
        let group = LearnedGroup {
            key: fixture_key.clone(),
            allow: 1,
            refuse: 0,
            citations: vec![text("reviewed-fixture").expect("citation")]
                .try_into()
                .expect("citation list"),
        };
        for floor in ["enforce", "audit", "allow"] {
            let policy = policy(floor, &fixture_request, true);
            let view = PolicyObservations::legacy(&policy);
            let observed = judge_observed(&view, &fixture_request, &fixture_key, || {
                Ok(SelectedLearned::<()>::Checked(group.clone()))
            })
            .expect("borrowed judgement");
            assert_eq!(
                serde_json::to_value(observed).expect("borrowed verdict"),
                serde_json::to_value(judge(&policy, &fixture_request).expect("legacy judgement"))
                    .expect("legacy verdict"),
                "{floor}"
            );
        }

        let unsafe_request = request("rm -rf \"$TARGET\"");
        let policy = policy("allow", &unsafe_request, true);
        let view = PolicyObservations::legacy(&policy);
        let key = key(&unsafe_request).expect("unsafe key");
        let observed = judge_observed::<()>(&view, &unsafe_request, &key, || {
            panic!("hygiene refusal must precede learned lookup")
        })
        .expect("hygiene verdict");
        assert_eq!(observed.judgement, Judgement::Refuse);
        assert_eq!(
            serde_json::to_value(observed).expect("borrowed hygiene verdict"),
            serde_json::to_value(judge(&policy, &unsafe_request).expect("legacy hygiene verdict"))
                .expect("legacy hygiene verdict"),
        );
    }

    /// ´claim:command:direct-agent-input-excludes-learned-history´
    /// ´test:unit:direct-judge-agent-input-excludes-learned-history´
    #[test]
    fn direct_judge_agent_input_excludes_learned_history() {
        let request = request("printf current request");
        let old_history = json!([{"id":"old-run:1","would_do":{"reason":"old-verdict-marker"},
            "label":{"request_id":"old-run:1","reason":"old-label-marker"}}]);
        assert!(old_history.to_string().contains("old-label-marker"));
        let input: Value = serde_json::from_slice(
            &super::agent::agent_input(&request, "command", "reviewed rubric".into())
                .expect("direct agent input"),
        )
        .expect("JSON agent input");
        assert_eq!(
            input["request"],
            serde_json::to_value(&request).expect("current request")
        );
        assert_eq!(input["capability_class"], "command");
        assert_eq!(input["reviewed_rubric"], "reviewed rubric");
        assert!(input.get("shape_record").is_none(), "{input}");
        for prior in ["old-run", "old-verdict-marker", "old-label-marker"] {
            assert!(
                !input.to_string().contains(prior),
                "prior history in direct input: {input}"
            );
        }
    }

    /// ´claim:command:direct-policy-observations-override-request-text-and-preserve-pending-audit´
    /// ´test:unit:direct-policy-observations-override-request-text-and-preserve-pending-audit´
    #[test]
    fn direct_policy_observations_override_request_text_and_preserve_pending_audit() {
        let request = request("printf fixture");
        let mut policy = policy("audit", &request, true);
        let verdict = judge(&policy, &request).expect("audit judgement");
        assert_eq!(verdict.judgement, Judgement::Refer);
        assert_eq!(
            verdict.escalation.expect("review").target,
            ReferralTarget::LoopReview
        );
        policy.registry = source(json!({"floor":"enforce"}));
        assert_eq!(
            judge(&policy, &request)
                .expect("enforce judgement")
                .judgement,
            Judgement::Allow
        );
        policy.modes = source(
            json!({"ledger":{"loop_settings":[],"classes":[]},"effective":{"command":{"correction_pending":true}}}),
        );
        assert_eq!(
            judge(&policy, &request).expect("pending audit").judgement,
            Judgement::Refer
        );
    }

    /// ´claim:command:direct-allow-mode-cannot-grant-estate-agent-failure-or-hygiene-refusal´
    /// ´test:unit:direct-allow-mode-cannot-grant-estate-agent-failure-or-hygiene-refusal´
    #[test]
    fn direct_allow_mode_cannot_grant_estate_agent_failure_or_hygiene_refusal() {
        let miss = request("printf fixture");
        let policy = policy("allow", &miss, false);
        let verdict = judge(&policy, &miss).expect("unconfigured profile");
        assert_eq!(verdict.judgement, Judgement::Refer);
        assert_eq!(verdict.scope.as_str(), "estate");
        assert_eq!(verdict.status, VerdictStatus::AgentFailure);
        let unsafe_request = request("rm -rf \"$TARGET\"");
        let verdict = judge(&policy, &unsafe_request).expect("hygiene refusal");
        assert_eq!(verdict.judgement, Judgement::Refuse);
        assert!(verdict.correction.is_some());
    }

    /// ´claim:command:unavailable-learned-observation-keeps-agent-fallback´
    /// ´test:unit:direct-selected-policy-distinguishes-absence-and-unavailability´
    #[test]
    fn direct_selected_policy_distinguishes_absence_and_unavailability() {
        use execute_command::snapshot::LearnedUnavailable;

        let fixture_request = request("printf fixture");
        let policy = policy("enforce", &fixture_request, false);
        let view = PolicyObservations::legacy(&policy);
        let fixture_key = key(&fixture_request).expect("command key");
        let absent = judge_observed(&view, &fixture_request, &fixture_key, || {
            Ok(SelectedLearned::<()>::Absent)
        })
        .expect("absent judgement");
        let unavailable = judge_observed(&view, &fixture_request, &fixture_key, || {
            Ok(SelectedLearned::<()>::Unavailable(
                LearnedUnavailable::Projection,
            ))
        })
        .expect("unavailable judgement");
        for verdict in [&absent, &unavailable] {
            assert_eq!(verdict.status, VerdictStatus::AgentFailure);
            assert_eq!(verdict.scope.as_str(), "estate");
            assert_eq!(verdict.reason.as_str(), "door-agent-unconfigured");
            assert!(
                verdict
                    .evidence
                    .as_slice()
                    .iter()
                    .any(|value| value.as_str() == "rubric:absent")
            );
        }
        assert!(
            !absent
                .evidence
                .as_slice()
                .iter()
                .any(|value| value.as_str() == "learned:unavailable")
        );
        assert!(
            unavailable
                .evidence
                .as_slice()
                .iter()
                .any(|value| value.as_str() == "learned:unavailable")
        );
    }

    /// ´claim:command:unavailable-learned-evidence-survives-mode-adjustment´
    /// ´test:unit:direct-selected-policy-retains-unavailable-through-mode-adjustment´
    #[test]
    fn direct_selected_policy_retains_unavailable_through_mode_adjustment() {
        use execute_command::snapshot::LearnedUnavailable;

        let fixture_request = request("printf fixture");
        let fixture_key = key(&fixture_request).expect("command key");
        for (floor, allow, refuse, expected) in [
            ("audit", 1, 0, Judgement::Refer),
            ("allow", 0, 1, Judgement::Allow),
        ] {
            let policy = policy(floor, &fixture_request, false);
            let view = PolicyObservations::legacy(&policy);
            let group = LearnedGroup {
                key: fixture_key.clone(),
                allow,
                refuse,
                citations: vec![text("agent-fixture").expect("citation")]
                    .try_into()
                    .expect("citation list"),
            };
            let MatchEvaluation::Decided(agent_verdict) =
                execute_command::checks::learned_exact_match(
                    &fixture_request,
                    &fixture_key,
                    Some(&group),
                )
                .expect("agent fixture verdict")
            else {
                panic!("agent fixture must decide");
            };
            let verdict = judge_observed_with(
                &view,
                &fixture_request,
                &fixture_key,
                || {
                    Ok(SelectedLearned::<()>::Unavailable(
                        LearnedUnavailable::Projection,
                    ))
                },
                || Ok(*agent_verdict),
            )
            .expect("mode-adjusted judgement");
            assert_eq!(verdict.judgement, expected, "{floor}");
            assert!(
                verdict
                    .evidence
                    .as_slice()
                    .iter()
                    .any(|value| value.as_str() == "learned:unavailable")
            );
            assert!(verdict.evidence.as_slice().iter().any(|value| {
                value
                    .as_str()
                    .starts_with(&format!("mode:{floor};would_do:"))
            }));
        }
    }
}
