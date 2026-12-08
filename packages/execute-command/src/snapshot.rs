//! Owner-published policy evidence; custody and publication belong to adapters.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::request::{LearnedGroup, MatchKey, ShapeError, Text, TextList};

const MAX_SNAPSHOT_BYTES: usize = 8 * 1_048_576;
const MAX_LEARNED_BYTES: usize = 4 * 1_048_576;
const MAX_GROUPS: usize = 512;
const MAX_MANIFEST_BYTES: usize = MAX_LEARNED_BYTES + 70 * MAX_GROUPS + 23;

fn canonical_bytes(value: &Value) -> Result<Vec<u8>, ShapeError> {
    fn append(value: &Value, bytes: &mut Vec<u8>) -> Result<(), ShapeError> {
        match value {
            Value::Object(object) => {
                bytes.push(b'{');
                let mut entries: Vec<_> = object.iter().collect();
                entries.sort_unstable_by_key(|(key, _)| *key);
                for (index, (key, member)) in entries.into_iter().enumerate() {
                    if index != 0 {
                        bytes.push(b',');
                    }
                    bytes.extend(serde_json::to_vec(key).map_err(|_| snapshot_shape())?);
                    bytes.push(b':');
                    append(member, bytes)?;
                }
                bytes.push(b'}');
            }
            Value::Array(array) => {
                bytes.push(b'[');
                for (index, member) in array.iter().enumerate() {
                    if index != 0 {
                        bytes.push(b',');
                    }
                    append(member, bytes)?;
                }
                bytes.push(b']');
            }
            other => bytes.extend(serde_json::to_vec(other).map_err(|_| snapshot_shape())?),
        }
        Ok(())
    }
    let mut bytes = Vec::new();
    append(value, &mut bytes)?;
    Ok(bytes)
}

const fn snapshot_shape() -> ShapeError {
    ShapeError("execute-command-record-shape")
}

fn full_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn canonical_value(bytes: &[u8]) -> Result<Value, ShapeError> {
    let value = serde_json::from_slice(bytes).map_err(|_| snapshot_shape())?;
    if canonical_bytes(&value)? != bytes {
        return Err(snapshot_shape());
    }
    Ok(value)
}

/// One source revision with its canonical content digest.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub revision: String,
    pub sha256: String,
    pub value: Value,
}

impl Source {
    /// Stamp an independently observed source revision and canonical value.
    ///
    /// # Errors
    /// Refuses a value that cannot be encoded.
    pub fn new(revision: String, value: Value) -> Result<Self, ShapeError> {
        let bytes =
            serde_json::to_vec(&value).map_err(|_| ShapeError("execute-command-record-shape"))?;
        Ok(Self {
            revision,
            sha256: crate::rubric::sha256_digest(&bytes),
            value,
        })
    }

    fn valid(&self) -> bool {
        !self.revision.is_empty()
            && serde_json::to_vec(&self.value)
                .is_ok_and(|bytes| crate::rubric::sha256_digest(&bytes) == self.sha256)
    }
}

/// Policy selected by the authenticated loop identity, never by request text.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PolicySnapshot {
    pub schema: u32,
    #[serde(rename = "loop")]
    pub loop_name: String,
    pub loop_uid: u32,
    pub written_at: String,
    pub door: bool,
    pub registry: Source,
    pub modes: Source,
    pub learned: Source,
    pub rubric: Source,
}

impl PolicySnapshot {
    /// Decode the current shape and verify every source digest.
    ///
    /// # Errors
    /// Refuses unknown shapes, incomplete evidence or inconsistent digests.
    pub fn decode(bytes: &[u8]) -> Result<Self, ShapeError> {
        let value: Self = serde_json::from_slice(bytes)
            .map_err(|_| ShapeError("execute-command-record-shape"))?;
        if value.schema != 1
            || value.loop_name.is_empty()
            || value.written_at.is_empty()
            || ![&value.registry, &value.modes, &value.learned, &value.rubric]
                .into_iter()
                .all(Source::valid)
        {
            return Err(ShapeError("execute-command-record-shape"));
        }
        Ok(value)
    }
}

/// Admitted identity supplied by a caller that has authenticated the policy root.
/// `root` must exactly equal the registry observation's root string.
/// This value is not itself proof of admission or custody.
#[derive(Clone, Copy, Debug)]
pub struct AdmittedPolicyBinding<'a> {
    pub loop_name: &'a str,
    pub loop_uid: u32,
    pub root: &'a str,
}

/// Schema-two learned projection binding, distinct from the inline source.
/// Both fields are required: unavailable uses an explicit null manifest.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LearnedManifestBinding {
    pub available: bool,
    /// Full SHA-256 of exact canonical manifest bytes. The admitted snapshot is
    /// the independent reference; an object supplier can replace object bytes
    /// but cannot thereby change this retained binding. Custody of the snapshot
    /// itself remains the caller's responsibility.
    pub manifest: Option<String>,
}

/// Small policy snapshot validated against retained admission evidence.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SmallPolicySnapshot {
    pub schema: u32,
    #[serde(rename = "loop")]
    pub loop_name: String,
    pub loop_uid: u32,
    pub written_at: String,
    pub door: bool,
    pub registry: Source,
    pub modes: Source,
    pub learned: LearnedManifestBinding,
    pub rubric: Source,
}

/// A snapshot refusal is distinct from an unavailable learned object.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SnapshotRefusal {
    Shape,
    Binding(BindingMember),
}

/// Admitted binding member that differs from the retained snapshot.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BindingMember {
    Loop,
    LoopUid,
    Root,
}

impl SmallPolicySnapshot {
    /// Validate retained canonical bytes and compare the admitted binding.
    /// The caller authenticates the binding and custody before calling.
    ///
    /// # Errors
    /// Refuses a malformed, noncanonical or differently bound snapshot.
    pub fn decode_admitted(
        bytes: &[u8],
        binding: AdmittedPolicyBinding<'_>,
    ) -> Result<Self, SnapshotRefusal> {
        if bytes.len() > MAX_SNAPSHOT_BYTES {
            return Err(SnapshotRefusal::Shape);
        }
        let value = canonical_value(bytes).map_err(|_| SnapshotRefusal::Shape)?;
        if !value
            .get("learned")
            .and_then(Value::as_object)
            .is_some_and(|learned| {
                learned.contains_key("available") && learned.contains_key("manifest")
            })
        {
            return Err(SnapshotRefusal::Shape);
        }
        let snapshot: Self = serde_json::from_value(value).map_err(|_| SnapshotRefusal::Shape)?;
        if snapshot.schema != 2
            || snapshot.loop_name.is_empty()
            || snapshot.written_at.is_empty()
            || ![&snapshot.registry, &snapshot.modes, &snapshot.rubric]
                .into_iter()
                .all(Source::valid)
            || snapshot.learned.available != snapshot.learned.manifest.is_some()
            || snapshot
                .learned
                .manifest
                .as_deref()
                .is_some_and(|digest| !full_digest(digest))
            || !snapshot.door && snapshot.learned.available
        {
            return Err(SnapshotRefusal::Shape);
        }
        if snapshot.loop_name != binding.loop_name {
            return Err(SnapshotRefusal::Binding(BindingMember::Loop));
        }
        if snapshot.loop_uid != binding.loop_uid {
            return Err(SnapshotRefusal::Binding(BindingMember::LoopUid));
        }
        if snapshot.registry.value["root"].as_str() != Some(binding.root) {
            return Err(SnapshotRefusal::Binding(BindingMember::Root));
        }
        Ok(snapshot)
    }
}

/// Object kind requested by digest; the adapter derives its fixed leaf name.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PolicyObjectKind {
    Manifest,
    Group,
}

fn read_required<E>(
    provider: &mut impl FnMut(PolicyObjectKind, &str, usize) -> Result<Vec<u8>, E>,
    kind: PolicyObjectKind,
    digest: &str,
    limit: usize,
) -> Result<Vec<u8>, LearnedUnavailable<E>> {
    provider(kind, digest, limit).map_err(|cause| LearnedUnavailable::Read {
        kind,
        digest: digest.to_owned(),
        cause,
    })
}

/// Why a required public object could not be verified. An adapter retains this
/// cause; an unavailable result is not a verified absence.
#[derive(Debug)]
pub enum LearnedUnavailable<E> {
    Projection,
    Read {
        kind: PolicyObjectKind,
        digest: String,
        cause: E,
    },
    Invalid {
        kind: PolicyObjectKind,
        digest: String,
        fault: ObjectFault,
    },
}

/// Neutral validation fault for an object returned by the adapter.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ObjectFault {
    ByteBound,
    DigestMismatch,
    NonCanonical,
    ShapeOrOrder,
    Citation,
}

/// One selected learned observation, retaining absence and unavailability apart.
///
/// Pass `Some(&group)` from Checked to `learned_exact_match`; pass `None` for
/// Absent and Unavailable. Only Unavailable adds adapter evidence
/// `learned:unavailable` when judgement reaches learned lookup.
#[derive(Debug)]
pub enum SelectedLearned<E> {
    Checked(LearnedGroup),
    Absent,
    Unavailable(LearnedUnavailable<E>),
}

/// Snapshot and exact-byte identity retained beside the selected observation.
#[derive(Debug)]
pub struct SelectedPolicy<E> {
    pub snapshot: SmallPolicySnapshot,
    pub snapshot_sha256: String,
    pub learned: SelectedLearned<E>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LearnedManifest {
    schema: u32,
    /// Each full SHA-256 binds exact canonical group bytes to a manifest whose
    /// digest was checked against the independently retained snapshot. The
    /// object supplier may substitute group bytes, but not that reference.
    groups: Vec<([String; 3], String)>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PublicLearnedGroup {
    allow: u64,
    refuse: u64,
    citations: Vec<String>,
}

fn checked_object(bytes: &[u8], digest: &str, limit: usize) -> Result<Value, ObjectFault> {
    if bytes.len() > limit {
        return Err(ObjectFault::ByteBound);
    }
    if crate::rubric::sha256_digest(bytes) != digest {
        return Err(ObjectFault::DigestMismatch);
    }
    let value = serde_json::from_slice(bytes).map_err(|_| ObjectFault::ShapeOrOrder)?;
    if canonical_bytes(&value).map_err(|_| ObjectFault::ShapeOrOrder)? != bytes {
        return Err(ObjectFault::NonCanonical);
    }
    Ok(value)
}

fn checked_manifest(bytes: &[u8], digest: &str) -> Result<LearnedManifest, ObjectFault> {
    let value = checked_object(bytes, digest, MAX_MANIFEST_BYTES)?;
    let manifest: LearnedManifest =
        serde_json::from_value(value).map_err(|_| ObjectFault::ShapeOrOrder)?;
    if manifest.schema != 1 || manifest.groups.len() > MAX_GROUPS {
        return Err(ObjectFault::ShapeOrOrder);
    }
    let mut previous: Option<&[String; 3]> = None;
    let mut key_bytes = 0usize;
    for (key, group_digest) in &manifest.groups {
        if previous.is_some_and(|prior| prior >= key) || !full_digest(group_digest) {
            return Err(ObjectFault::ShapeOrOrder);
        }
        let key_len = canonical_bytes(&serde_json::json!(key))
            .map_err(|_| ObjectFault::ShapeOrOrder)?
            .len();
        key_bytes = key_bytes
            .checked_add(key_len)
            .ok_or(ObjectFault::ByteBound)?;
        previous = Some(key);
    }
    if key_bytes > MAX_LEARNED_BYTES {
        return Err(ObjectFault::ByteBound);
    }
    if bytes.len()
        != if manifest.groups.is_empty() {
            24
        } else {
            key_bytes
                .checked_add(70 * manifest.groups.len() + 23)
                .ok_or(ObjectFault::ByteBound)?
        }
    {
        return Err(ObjectFault::ShapeOrOrder);
    }
    Ok(manifest)
}

fn checked_group(bytes: &[u8], digest: &str, key: &MatchKey) -> Result<LearnedGroup, ObjectFault> {
    let value = checked_object(bytes, digest, MAX_LEARNED_BYTES)?;
    let group: PublicLearnedGroup =
        serde_json::from_value(value).map_err(|_| ObjectFault::ShapeOrOrder)?;
    if group.citations.len() > 8
        || (group.allow != 0 || group.refuse != 0) && group.citations.is_empty()
        || group
            .citations
            .iter()
            .any(|id| id.len() > 160 || id.trim().is_empty())
    {
        return Err(ObjectFault::Citation);
    }
    let citations: Vec<Text> = group
        .citations
        .into_iter()
        .map(Text::try_from)
        .collect::<Result<_, _>>()
        .map_err(|_| ObjectFault::Citation)?;
    Ok(LearnedGroup {
        key: key.clone(),
        allow: group.allow,
        refuse: group.refuse,
        citations: TextList::try_from(citations).map_err(|_| ObjectFault::Citation)?,
    })
}

/// Verify one selected learned group against retained admitted snapshot bytes.
///
/// `read_object` must read only the kind and full digest requested, enforce its
/// supplied byte bound, and return a distinguished custody or read failure.
/// Every requested digest has first passed the full 64-lowercase-hex check.
/// `snapshot.door` remains available to distinguish an absent door from an
/// explicitly unavailable learned projection; either returns Unavailable.
///
/// # Errors
/// Refuses a malformed, noncanonical or differently bound snapshot before any
/// object read. A snapshot refusal does not enter judgement. Damaged required
/// objects instead return `Unavailable` with a typed validation cause.
pub fn read_selected_group<E>(
    snapshot_bytes: &[u8],
    binding: AdmittedPolicyBinding<'_>,
    key: &MatchKey,
    mut read_object: impl FnMut(PolicyObjectKind, &str, usize) -> Result<Vec<u8>, E>,
) -> Result<SelectedPolicy<E>, SnapshotRefusal> {
    let snapshot = SmallPolicySnapshot::decode_admitted(snapshot_bytes, binding)?;
    // This exact-byte digest is retained evidence, not authentication: the
    // caller must retain and authenticate the admitted snapshot independently.
    let snapshot_sha256 = crate::rubric::sha256_digest(snapshot_bytes);
    let Some(manifest_digest) = snapshot.learned.manifest.as_deref() else {
        return Ok(SelectedPolicy {
            snapshot,
            snapshot_sha256,
            learned: SelectedLearned::Unavailable(LearnedUnavailable::Projection),
        });
    };
    let learned = match read_required(
        &mut read_object,
        PolicyObjectKind::Manifest,
        manifest_digest,
        MAX_MANIFEST_BYTES,
    ) {
        Err(cause) => SelectedLearned::Unavailable(cause),
        Ok(bytes) => match checked_manifest(&bytes, manifest_digest) {
            Err(fault) => SelectedLearned::Unavailable(LearnedUnavailable::Invalid {
                kind: PolicyObjectKind::Manifest,
                digest: manifest_digest.to_owned(),
                fault,
            }),
            Ok(manifest) => {
                let selected = manifest.groups.into_iter().find(|(parts, _)| {
                    parts[0] == key.class.as_str()
                        && parts[1] == key.operation.as_str()
                        && parts[2] == key.shape_key.as_str()
                });
                match selected {
                    None => SelectedLearned::Absent,
                    Some((_, group_digest)) => match read_required(
                        &mut read_object,
                        PolicyObjectKind::Group,
                        &group_digest,
                        MAX_LEARNED_BYTES,
                    ) {
                        Err(cause) => SelectedLearned::Unavailable(cause),
                        Ok(bytes) => checked_group(&bytes, &group_digest, key).map_or_else(
                            |fault| {
                                SelectedLearned::Unavailable(LearnedUnavailable::Invalid {
                                    kind: PolicyObjectKind::Group,
                                    digest: group_digest,
                                    fault,
                                })
                            },
                            SelectedLearned::Checked,
                        ),
                    },
                }
            }
        },
    };
    Ok(SelectedPolicy {
        snapshot,
        snapshot_sha256,
        learned,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::request::{Binding, MatchEvaluation};
    use serde_json::json;

    fn key() -> MatchKey {
        MatchKey {
            class: Text::try_from("compute".to_owned()).expect("class"),
            operation: Text::try_from("run".to_owned()).expect("operation"),
            shape_key: Text::try_from("fixture".to_owned()).expect("shape"),
        }
    }

    fn admitted() -> AdmittedPolicyBinding<'static> {
        AdmittedPolicyBinding {
            loop_name: "fixture",
            loop_uid: 41001,
            root: "/fixture/root",
        }
    }

    fn small(mut manifest: Option<String>, door: bool) -> Vec<u8> {
        let registry = Source::new("r1".into(), json!({"root":"/fixture/root"})).expect("source");
        let source = Source::new("r1".into(), json!({"floor":"audit"})).expect("source");
        let available = manifest.is_some();
        let value = json!({
            "schema":2,"loop":"fixture","loop_uid":41001,"written_at":"1",
            "door":door,"registry":registry,"modes":source,"rubric":source,
            "learned":{"available":available,"manifest":manifest.take()}
        });
        canonical_bytes(&value).expect("canonical snapshot")
    }

    fn group_bytes(allow: u64, refuse: u64) -> Vec<u8> {
        canonical_bytes(&json!({"allow":allow,"refuse":refuse,"citations":["label-1"]}))
            .expect("group")
    }

    fn manifest_bytes(mut entries: Value) -> Vec<u8> {
        canonical_bytes(&json!({"groups":entries.take(),"schema":1})).expect("manifest")
    }

    fn selected(
        snapshot: &[u8],
        manifest_bytes: &[u8],
        group_bytes: &[u8],
    ) -> (
        SelectedPolicy<&'static str>,
        Vec<(PolicyObjectKind, String, usize)>,
    ) {
        let mut calls = Vec::new();
        let result = read_selected_group(snapshot, admitted(), &key(), |kind, digest, limit| {
            calls.push((kind, digest.to_owned(), limit));
            Ok(match kind {
                PolicyObjectKind::Manifest => manifest_bytes.to_vec(),
                PolicyObjectKind::Group => group_bytes.to_vec(),
            })
        })
        .expect("admitted snapshot");
        (result, calls)
    }

    /// ´claim:snapshot:selected-policy-validates-retained-envelope-before-object-reads´
    /// ´test:unit:selected-policy-validates-retained-envelope-before-object-reads´
    #[test]
    fn selected_policy_validates_retained_envelope_before_object_reads() {
        let digest = "a".repeat(64);
        let intact = small(Some(digest), true);
        let mut invalid = Vec::new();
        let mut value: Value = serde_json::from_slice(&intact).expect("value");
        for field in ["schema", "door"] {
            let mut changed = value.clone();
            changed[field] = match field {
                "schema" => json!(1),
                _ => json!(false),
            };
            invalid.push(canonical_bytes(&changed).expect("changed"));
        }
        value["registry"]["value"]["root"] = json!("/other/root");
        invalid.push(canonical_bytes(&value).expect("root"));
        let mut value: Value = serde_json::from_slice(&intact).expect("value");
        value["modes"]["value"]["floor"] = json!("allow");
        invalid.push(canonical_bytes(&value).expect("source"));
        let mut value: Value = serde_json::from_slice(&intact).expect("value");
        value["learned"]["available"] = json!(false);
        invalid.push(canonical_bytes(&value).expect("availability"));
        let mut value: Value = serde_json::from_slice(&intact).expect("value");
        value["learned"]
            .as_object_mut()
            .expect("learned")
            .remove("manifest");
        invalid.push(canonical_bytes(&value).expect("missing manifest"));
        let mut value: Value = serde_json::from_slice(&small(None, true)).expect("value");
        value["learned"]
            .as_object_mut()
            .expect("learned")
            .remove("manifest");
        invalid.push(canonical_bytes(&value).expect("missing null manifest"));
        let mut value: Value = serde_json::from_slice(&intact).expect("value");
        value["extra"] = json!(true);
        invalid.push(canonical_bytes(&value).expect("extra"));
        invalid.push(
            serde_json::to_vec_pretty(&serde_json::from_slice::<Value>(&intact).expect("value"))
                .expect("noncanonical"),
        );
        invalid.push(b"{malformed".to_vec());
        for bytes in invalid {
            let mut called = false;
            let result = read_selected_group(&bytes, admitted(), &key(), |_, _, _| {
                called = true;
                Ok::<_, ()>(Vec::new())
            });
            assert_eq!(
                result.expect_err("snapshot refusal"),
                SnapshotRefusal::Shape
            );
            assert!(!called);
        }
        for (binding, member) in [
            (
                AdmittedPolicyBinding {
                    loop_name: "other",
                    ..admitted()
                },
                BindingMember::Loop,
            ),
            (
                AdmittedPolicyBinding {
                    loop_uid: 41002,
                    ..admitted()
                },
                BindingMember::LoopUid,
            ),
            (
                AdmittedPolicyBinding {
                    root: "/other/root",
                    ..admitted()
                },
                BindingMember::Root,
            ),
        ] {
            let mut called = false;
            assert_eq!(
                read_selected_group(&intact, binding, &key(), |_, _, _| {
                    called = true;
                    Ok::<_, ()>(Vec::new())
                })
                .expect_err("binding refusal"),
                SnapshotRefusal::Binding(member)
            );
            assert!(!called);
        }
    }

    /// ´claim:snapshot:selected-policy-distinguishes-absence-from-unavailability´
    /// ´test:unit:selected-policy-distinguishes-absence-from-unavailability´
    #[test]
    fn selected_policy_distinguishes_absence_from_unavailability() {
        let empty = manifest_bytes(json!([]));
        let (result, calls) = selected(
            &small(Some(crate::rubric::sha256_digest(&empty)), true),
            &empty,
            &[],
        );
        assert!(matches!(result.learned, SelectedLearned::Absent));
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, PolicyObjectKind::Manifest);
        for door in [true, false] {
            let mut called = false;
            let result = read_selected_group(&small(None, door), admitted(), &key(), |_, _, _| {
                called = true;
                Ok::<_, ()>(Vec::new())
            })
            .expect("unavailable projection");
            assert!(matches!(
                result.learned,
                SelectedLearned::Unavailable(LearnedUnavailable::Projection)
            ));
            assert!(!called);
        }
        let digest = crate::rubric::sha256_digest(&empty);
        let result =
            read_selected_group(&small(Some(digest), true), admitted(), &key(), |_, _, _| {
                Err::<Vec<u8>, _>("missing")
            })
            .expect("retained snapshot");
        assert!(matches!(
            result.learned,
            SelectedLearned::Unavailable(LearnedUnavailable::Read {
                cause: "missing",
                ..
            })
        ));
        let group = group_bytes(1, 0);
        let manifest = manifest_bytes(json!([[
            ["compute", "run", "fixture"],
            crate::rubric::sha256_digest(&group)
        ]]));
        let snapshot = small(Some(crate::rubric::sha256_digest(&manifest)), true);
        let mut calls = Vec::new();
        let result = read_selected_group(&snapshot, admitted(), &key(), |kind, _, _| {
            calls.push(kind);
            match kind {
                PolicyObjectKind::Manifest => Ok(manifest.clone()),
                PolicyObjectKind::Group => Err("missing group"),
            }
        })
        .expect("retained snapshot");
        assert_eq!(calls, [PolicyObjectKind::Manifest, PolicyObjectKind::Group]);
        assert!(matches!(
            result.learned,
            SelectedLearned::Unavailable(LearnedUnavailable::Read {
                cause: "missing group",
                ..
            })
        ));
    }

    /// ´claim:snapshot:selected-policy-checks-only-the-selected-object´
    /// ´test:unit:selected-policy-checks-only-the-selected-object´
    #[test]
    fn selected_policy_checks_only_the_selected_object() {
        let group = group_bytes(1, 0);
        let group_digest = crate::rubric::sha256_digest(&group);
        let manifest = manifest_bytes(json!([
            [["alpha", "run", "fixture"], "a".repeat(64)],
            [["compute", "run", "fixture"], group_digest],
            [["zeta", "run", "fixture"], "b".repeat(64)]
        ]));
        let snapshot = small(Some(crate::rubric::sha256_digest(&manifest)), true);
        let (result, calls) = selected(&snapshot, &manifest, &group);
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].0, PolicyObjectKind::Manifest);
        assert_eq!(calls[1].0, PolicyObjectKind::Group);
        assert_eq!(calls[0].1, crate::rubric::sha256_digest(&manifest));
        assert_eq!(calls[1].1, group_digest);
        assert_eq!(calls[0].2, MAX_MANIFEST_BYTES);
        assert_eq!(calls[1].2, MAX_LEARNED_BYTES);
        assert_eq!(
            result.snapshot_sha256,
            crate::rubric::sha256_digest(&snapshot)
        );
        let SelectedLearned::Checked(checked) = result.learned else {
            panic!("checked group")
        };
        let binding = Binding {
            request_id: Text::try_from("request".to_owned()).expect("request"),
            context_digest: Text::try_from("context".to_owned()).expect("context"),
        };
        for (allow, refuse, expected) in [
            (1, 0, Some(crate::request::Judgement::Allow)),
            (0, 1, Some(crate::request::Judgement::Refuse)),
            (1, 1, None),
        ] {
            let group = group_bytes(allow, refuse);
            let digest = crate::rubric::sha256_digest(&group);
            let manifest = manifest_bytes(json!([[["compute", "run", "fixture"], digest]]));
            let snapshot = small(Some(crate::rubric::sha256_digest(&manifest)), true);
            let (result, _) = selected(&snapshot, &manifest, &group);
            let SelectedLearned::Checked(group) = result.learned else {
                panic!("checked group")
            };
            let evaluation =
                crate::checks::learned_exact_match(&binding, &key(), Some(&group)).expect("match");
            match (evaluation, expected) {
                (MatchEvaluation::Decided(verdict), Some(expected)) => {
                    assert_eq!(verdict.judgement, expected);
                }
                (MatchEvaluation::Undecided { .. }, None) => {}
                _ => panic!("selected label disagrees with learned match"),
            }
        }
        assert_eq!(checked.key, key());
        assert!(matches!(
            crate::checks::learned_exact_match(&binding, &key(), None).expect("absence"),
            MatchEvaluation::Undecided { .. }
        ));
    }

    /// ´claim:snapshot:selected-policy-rejects-damaged-manifests-without-group-reads´
    /// ´test:unit:selected-policy-rejects-damaged-manifests-without-group-reads´
    #[test]
    fn selected_policy_rejects_damaged_manifests_without_group_reads() {
        let digest = "a".repeat(64);
        let cases = [
            manifest_bytes(json!([
                [["compute", "run", "fixture"], digest],
                [["compute", "run", "fixture"], digest]
            ])),
            manifest_bytes(json!([
                [["z", "run", "fixture"], digest],
                [["a", "run", "fixture"], digest]
            ])),
            canonical_bytes(&json!({"schema":2,"groups":[]})).expect("schema"),
            canonical_bytes(&json!({"schema":1,"groups":[],"extra":true})).expect("extra"),
            canonical_bytes(&json!({"schema":1,"groups":[[["compute","run"],digest]]}))
                .expect("key"),
            b"not json".to_vec(),
        ];
        for bytes in cases {
            let snapshot = small(Some(crate::rubric::sha256_digest(&bytes)), true);
            let (result, calls) = selected(&snapshot, &bytes, &[]);
            assert!(matches!(
                result.learned,
                SelectedLearned::Unavailable(LearnedUnavailable::Invalid {
                    kind: PolicyObjectKind::Manifest,
                    ..
                })
            ));
            assert_eq!(calls.len(), 1);
        }
        let canonical = manifest_bytes(json!([]));
        for substituted in [
            manifest_bytes(json!([[["other", "run", "fixture"], digest]])),
            serde_json::to_vec_pretty(&json!({"schema":1,"groups":[]})).expect("pretty"),
        ] {
            let snapshot = small(Some(crate::rubric::sha256_digest(&canonical)), true);
            let (result, calls) = selected(&snapshot, &substituted, &[]);
            assert!(matches!(
                result.learned,
                SelectedLearned::Unavailable(LearnedUnavailable::Invalid {
                    kind: PolicyObjectKind::Manifest,
                    ..
                })
            ));
            assert_eq!(calls.len(), 1);
        }
    }

    /// ´claim:snapshot:selected-policy-checks-derived-manifest-bound´
    /// ´test:unit:selected-policy-checks-derived-manifest-bound´
    #[test]
    fn selected_policy_checks_derived_manifest_bound() {
        let group_digest = "a".repeat(64);
        let entries: Vec<_> = (0..MAX_GROUPS)
            .map(|index| {
                let shape = format!("{index:03}{}", "x".repeat(8169));
                json!([["compute", "run", shape], group_digest])
            })
            .collect();
        let bytes = manifest_bytes(json!(entries));
        assert_eq!(bytes.len(), MAX_MANIFEST_BYTES);
        let snapshot = small(Some(crate::rubric::sha256_digest(&bytes)), true);
        let (result, calls) = selected(&snapshot, &bytes, &[]);
        assert!(matches!(result.learned, SelectedLearned::Absent));
        assert_eq!(calls.len(), 1);
        let mut too_large: Value = serde_json::from_slice(&bytes).expect("manifest");
        too_large["groups"][0][0][2] = json!(format!("000{}", "x".repeat(8170)));
        let too_large = canonical_bytes(&too_large).expect("oversized manifest");
        assert_eq!(too_large.len(), MAX_MANIFEST_BYTES + 1);
        let snapshot = small(Some(crate::rubric::sha256_digest(&too_large)), true);
        let (result, calls) = selected(&snapshot, &too_large, &[]);
        assert!(matches!(
            result.learned,
            SelectedLearned::Unavailable(LearnedUnavailable::Invalid {
                kind: PolicyObjectKind::Manifest,
                ..
            })
        ));
        assert_eq!(calls.len(), 1);
        let large_key = "x".repeat(MAX_LEARNED_BYTES);
        let over_key = manifest_bytes(json!([[["compute", "run", large_key], "a".repeat(64)]]));
        assert!(over_key.len() <= MAX_MANIFEST_BYTES);
        let snapshot = small(Some(crate::rubric::sha256_digest(&over_key)), true);
        let (result, calls) = selected(&snapshot, &over_key, &[]);
        assert!(matches!(
            result.learned,
            SelectedLearned::Unavailable(LearnedUnavailable::Invalid {
                kind: PolicyObjectKind::Manifest,
                fault: ObjectFault::ByteBound,
                ..
            })
        ));
        assert_eq!(calls.len(), 1);
    }

    /// ´claim:snapshot:selected-policy-does-not-use-substituted-groups´
    /// ´test:unit:selected-policy-does-not-use-substituted-groups´
    #[test]
    fn selected_policy_does_not_use_substituted_groups() {
        let original = group_bytes(1, 0);
        let manifest = manifest_bytes(json!([[
            ["compute", "run", "fixture"],
            crate::rubric::sha256_digest(&original)
        ]]));
        let snapshot = small(Some(crate::rubric::sha256_digest(&manifest)), true);
        let cases = [
            group_bytes(0, 1),
            serde_json::to_vec_pretty(&json!({"allow":1,"refuse":0,"citations":["label-1"]}))
                .expect("pretty"),
            b"invalid".to_vec(),
        ];
        for bytes in cases {
            let (result, calls) = selected(&snapshot, &manifest, &bytes);
            assert!(matches!(
                result.learned,
                SelectedLearned::Unavailable(LearnedUnavailable::Invalid {
                    kind: PolicyObjectKind::Group,
                    ..
                })
            ));
            assert_eq!(calls.len(), 2);
        }
        for (value, expected) in [
            (
                json!({"allow":1,"refuse":0,"citations":[]}),
                ObjectFault::Citation,
            ),
            (
                json!({"allow":1,"refuse":0,"citations":[""]}),
                ObjectFault::Citation,
            ),
            (
                json!({"allow":1,"refuse":0,"citations":[" \t\n"]}),
                ObjectFault::Citation,
            ),
            (
                json!({"allow":1,"refuse":0,"citations":["\u{2003}"]}),
                ObjectFault::Citation,
            ),
            (
                json!({"allow":1,"refuse":0,"citations":["x".repeat(161)]}),
                ObjectFault::Citation,
            ),
            (
                json!({"allow":1,"refuse":0,"citations":[format!("{}x", "é".repeat(80))]}),
                ObjectFault::Citation,
            ),
            (
                json!({"allow":1,"refuse":0,"citations":["a","b","c","d","e","f","g","h","i"]}),
                ObjectFault::Citation,
            ),
            (
                json!({"allow":1,"refuse":0,"citations":["label-1"],"history":[]}),
                ObjectFault::ShapeOrOrder,
            ),
        ] {
            let group = canonical_bytes(&value).expect("group");
            let manifest = manifest_bytes(json!([[
                ["compute", "run", "fixture"],
                crate::rubric::sha256_digest(&group)
            ]]));
            let snapshot = small(Some(crate::rubric::sha256_digest(&manifest)), true);
            let (result, _) = selected(&snapshot, &manifest, &group);
            assert!(matches!(
                result.learned,
                SelectedLearned::Unavailable(LearnedUnavailable::Invalid {
                    kind: PolicyObjectKind::Group,
                    fault,
                    ..
                }) if fault == expected
            ));
        }
        for citation in ["é".repeat(80), " \u{2003}label \t".to_owned()] {
            let group = canonical_bytes(&json!({"allow":1,"refuse":0,"citations":[citation]}))
                .expect("group");
            let manifest = manifest_bytes(json!([[
                ["compute", "run", "fixture"],
                crate::rubric::sha256_digest(&group)
            ]]));
            let snapshot = small(Some(crate::rubric::sha256_digest(&manifest)), true);
            let (result, _) = selected(&snapshot, &manifest, &group);
            let SelectedLearned::Checked(checked) = result.learned else {
                panic!("valid citation must be checked");
            };
            assert_eq!(checked.citations.as_slice()[0].as_str(), citation);
        }
    }

    /// ´claim:snapshot:selected-policy-reports-object-validation-faults´
    /// ´test:unit:selected-policy-reports-object-validation-faults´
    #[test]
    fn selected_policy_reports_object_validation_faults() {
        let empty = manifest_bytes(json!([]));
        for (bytes, retained_digest, expected) in [
            (
                b"different".to_vec(),
                crate::rubric::sha256_digest(&empty),
                ObjectFault::DigestMismatch,
            ),
            (
                b"broken".to_vec(),
                crate::rubric::sha256_digest(b"broken"),
                ObjectFault::ShapeOrOrder,
            ),
            (
                serde_json::to_vec_pretty(&json!({"schema":1,"groups":[]})).expect("pretty"),
                crate::rubric::sha256_digest(
                    &serde_json::to_vec_pretty(&json!({"schema":1,"groups":[]})).expect("pretty"),
                ),
                ObjectFault::NonCanonical,
            ),
        ] {
            let snapshot = small(Some(retained_digest), true);
            let (result, _) = selected(&snapshot, &bytes, &[]);
            assert!(matches!(result.learned,
                SelectedLearned::Unavailable(LearnedUnavailable::Invalid {
                    kind: PolicyObjectKind::Manifest, fault, ..
                }) if fault == expected));
        }
        let oversized = vec![b'x'; MAX_MANIFEST_BYTES + 1];
        let snapshot = small(Some(crate::rubric::sha256_digest(&oversized)), true);
        let (result, _) = selected(&snapshot, &oversized, &[]);
        assert!(matches!(
            result.learned,
            SelectedLearned::Unavailable(LearnedUnavailable::Invalid {
                fault: ObjectFault::ByteBound,
                ..
            })
        ));
        let invalid_citation =
            canonical_bytes(&json!({"allow":1,"refuse":0,"citations":[]})).expect("group");
        let manifest = manifest_bytes(json!([[
            ["compute", "run", "fixture"],
            crate::rubric::sha256_digest(&invalid_citation)
        ]]));
        let snapshot = small(Some(crate::rubric::sha256_digest(&manifest)), true);
        let (result, _) = selected(&snapshot, &manifest, &invalid_citation);
        assert!(matches!(
            result.learned,
            SelectedLearned::Unavailable(LearnedUnavailable::Invalid {
                kind: PolicyObjectKind::Group,
                fault: ObjectFault::Citation,
                ..
            })
        ));
        let noncanonical_group = serde_json::to_vec_pretty(&json!({
            "allow":1,"refuse":0,"citations":["label-1"]
        }))
        .expect("pretty group");
        let manifest = manifest_bytes(json!([[
            ["compute", "run", "fixture"],
            crate::rubric::sha256_digest(&noncanonical_group)
        ]]));
        let snapshot = small(Some(crate::rubric::sha256_digest(&manifest)), true);
        let (result, _) = selected(&snapshot, &manifest, &noncanonical_group);
        assert!(matches!(
            result.learned,
            SelectedLearned::Unavailable(LearnedUnavailable::Invalid {
                kind: PolicyObjectKind::Group,
                fault: ObjectFault::NonCanonical,
                ..
            })
        ));
    }

    /// ´claim:snapshot:policy-snapshot-rejects-unknown-shapes-and-changed-observations´
    /// ´test:unit:policy-snapshot-rejects-unknown-shapes-and-changed-observations´
    #[test]
    fn policy_snapshot_rejects_unknown_shapes_and_changed_observations() {
        let source = Source::new("revision-1".into(), json!({"floor":"audit"})).expect("source");
        let snapshot = PolicySnapshot {
            schema: 1,
            loop_name: "fixture".into(),
            loop_uid: 41001,
            written_at: "1".into(),
            door: false,
            registry: source.clone(),
            modes: source.clone(),
            learned: source.clone(),
            rubric: source,
        };
        let encoded = serde_json::to_vec(&snapshot).expect("snapshot");
        PolicySnapshot::decode(&encoded).expect("intact observations");
        let original = serde_json::to_value(snapshot).expect("value");
        let mut changed = original.clone();
        changed["registry"]["value"]["floor"] = json!("allow");
        let mut unknown = original.clone();
        unknown["schema"] = json!(2);
        let mut extra = original;
        extra["owner_uid"] = json!(1000);
        for invalid in [changed, unknown, extra] {
            assert_eq!(
                PolicySnapshot::decode(&serde_json::to_vec(&invalid).expect("fixture"))
                    .expect_err("strict shape")
                    .0,
                "execute-command-record-shape"
            );
        }
    }
}
