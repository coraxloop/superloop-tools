// SPDX-License-Identifier: GPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Torrust project contributors

//! Bounded, caller-owned execution observations.
//!
//! Measurements are side effects of scopes only. They never enter a report or
//! influence the value returned by the measured computation
//! (´[TOOLS-inv:output:observation-never-judges]´).

use serde::{Deserialize, Serialize};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::marker::PhantomData;
use std::rc::Rc;
use std::time::Instant;
pub(super) const OBSERVATION_ROW_RESERVATION: usize = 2_048;
const ROW_RESERVATION: usize = OBSERVATION_ROW_RESERVATION;

const MAX_ROWS: usize = 1_024;
const MAX_DEPTH: usize = 64;
const MAX_REPRESENTATION_BYTES: usize = 524_288;
const COARSE_ROWS: usize = 64;
const COARSE_BYTES: usize = 262_144;
// Each retained row reserves 2,048 bytes. The two 256 KiB pools hold at most
// 64 coarse rows and 128 detail rows, so retention stops at 192 rows.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Operation {
    Check,
    Unadmitted,
}

impl Operation {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Check => "check",
            Self::Unadmitted => "unadmitted",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Entry {
    Cli,
    LibraryRoot,
    LibraryConfiguration,
    LibraryPlan,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CoverageEnd {
    SemanticPublication,
    LibraryReturn,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Schedule {
    Serial,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Coverage {
    pub entry: Entry,
    pub end: CoverageEnd,
    pub schedule: Schedule,
    pub profile: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Output {
    Direct,
    Build,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Publication {
    NotAttempted,
    Complete,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StageMode {
    Admit,
    Read,
    Evaluate,
    Verify,
    Publish,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StageOutcome {
    Completed,
    Refused,
    Unwound,
}

impl StageOutcome {
    const fn wire(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::Refused => "refused",
            Self::Unwound => "unwound",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FailureClass {
    Usage,
    Terminal,
    Configuration,
    Plan,
    Reader,
    Publication,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkCounter {
    ArtifactReadAttempts,
    ArtifactBytesRead,
    ReadAttempts,
    FilesRead,
    BytesRead,
    ReadFailures,
    ChecksRun,
    ParseAttempts,
    ParseFailures,
    ReaderLaunchAttempts,
    ReaderLaunches,
    ResolutionRequests,
    ResolutionFailures,
    CacheRequests,
    CacheHits,
    CacheMisses,
    DestinationsCompared,
    DestinationsWritten,
    BytesWritten,
}

impl WorkCounter {
    pub const UNMEASURED: [Self; 12] = [
        Self::ParseAttempts,
        Self::ParseFailures,
        Self::ReaderLaunchAttempts,
        Self::ReaderLaunches,
        Self::ResolutionRequests,
        Self::ResolutionFailures,
        Self::CacheRequests,
        Self::CacheHits,
        Self::CacheMisses,
        Self::DestinationsCompared,
        Self::DestinationsWritten,
        Self::BytesWritten,
    ];
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CounterScope(pub BTreeMap<WorkCounter, String>);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Limit {
    Entries,
    Bytes,
    Depth,
    Dimensions,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Loss {
    pub stages: u64,
    pub dimensions: u64,
    pub limits: Vec<Limit>,
}

impl Loss {
    pub fn add_limit(&mut self, limit: Limit) {
        if !self.limits.contains(&limit) {
            self.limits.push(limit);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StageObservation {
    pub parent: Option<usize>,
    pub name: String,
    pub mode: StageMode,
    pub elapsed_ns: u64,
    pub invocations: u64,
    pub outcome: StageOutcome,
    pub counts: BTreeMap<WorkCounter, u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub policy: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure_class: Option<FailureClass>,
    #[serde(skip_serializing_if = "is_false", default)]
    pub saturated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lost_outcomes: Option<u64>,
    #[serde(skip_serializing_if = "is_false", default)]
    pub counts_collapsed: bool,
}

#[allow(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde calls this predicate by reference"
)]
const fn is_false(value: &bool) -> bool {
    !*value
}

impl StageObservation {
    #[must_use]
    pub fn root(name: &str) -> Self {
        Self::new(None, name, StageMode::Verify)
    }

    #[must_use]
    pub fn child(parent: usize, name: &str, mode: StageMode) -> Self {
        Self::new(Some(parent), name, mode)
    }

    fn new(parent: Option<usize>, name: &str, mode: StageMode) -> Self {
        Self {
            parent,
            name: name.to_owned(),
            mode,
            elapsed_ns: 0,
            invocations: 1,
            outcome: StageOutcome::Completed,
            counts: BTreeMap::new(),
            policy: None,
            owner: None,
            failure_class: None,
            saturated: false,
            lost_outcomes: None,
            counts_collapsed: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OperationObservation {
    pub schema: u32,
    pub operation: Operation,
    pub coverage: Coverage,
    pub output: Output,
    pub exit_code: Option<u8>,
    pub publication: Publication,
    pub detail_complete: bool,
    pub counter_scope: CounterScope,
    pub unmeasured: Vec<WorkCounter>,
    pub loss: Loss,
    pub stages: Vec<StageObservation>,
}

fn valid_token(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

impl OperationObservation {
    /// Validate closed dimensions, order and encoded size before any stderr write.
    ///
    /// # Errors
    /// Returns invalid-data when the payload exceeds a bound or breaks its tree shape.
    pub fn validate(&self) -> io::Result<()> {
        if self.schema != 1
            || self.coverage.profile != "check-coarse-v1"
            || self.stages.is_empty()
            || self.stages.len() > MAX_ROWS
            || self.stages[0].parent.is_some()
        {
            return Err(invalid_observation());
        }
        let mut depths = Vec::with_capacity(self.stages.len());
        for (index, row) in self.stages.iter().enumerate() {
            if index != 0 && row.parent.is_none_or(|parent| parent >= index) {
                return Err(invalid_observation());
            }
            let depth = row.parent.map_or(1, |parent| depths[parent] + 1);
            if depth > 64
                || !valid_token(&row.name)
                || row.policy.as_deref().is_some_and(|name| !valid_token(name))
                || row.owner.as_deref().is_some_and(|name| !valid_token(name))
                || row.counts.len() > 24
                || serde_json::to_vec(row)?.len() > ROW_RESERVATION
            {
                return Err(invalid_observation());
            }
            depths.push(depth);
        }
        if serde_json::to_vec(self)?.len() > MAX_REPRESENTATION_BYTES {
            return Err(invalid_observation());
        }
        Ok(())
    }
}

fn invalid_observation() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid observation payload")
}

thread_local! {
    static ACTIVE: RefCell<Option<Rc<RefCell<Collector>>>> = const { RefCell::new(None) };
}

/// A stage in the first check profile. Names are fixed and contain no input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum StageId {
    StartupIdentity,
    AdmissionArguments,
    AdmissionSetup,
    AdmissionOutput,
    ConfigurationLoad,
    PlanCompile,
    ReaderPrepare,
    CheckEvaluate,
    InventorySelect,
    InventoryTests,
    InventoryTodos,
    InventoryLegacy,
    InventoryClaims,
    InventoryConstants,
    CodeHarvest,
    LabelsRead,
    LabelsAnalyze,
    LabelsReach,
    LabelsHarvest,
    LabelsResolve,
    LabelsTrack,
    CoverageEvaluate,
    IndexesCheck,
    MatricesPlan,
    MatricesCheck,
    AssembliesCheck,
    MigrationsCheck,
    LayersCheck,
    ConfigurationCheck,
    DependenciesCheck,
    SpdxCheck,
    InterchangeCheck,
    NamesCheck,
    ReferencesCheck,
    FindingsCollect,
    PublicSetCheck,
    FindingsAttribute,
    ResultConstruct,
    ResultPublish,
}

impl StageId {
    /// Stable token in the wire stage table.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::StartupIdentity => "startup.identity",
            Self::AdmissionArguments => "admission.arguments",
            Self::AdmissionSetup => "admission.setup",
            Self::AdmissionOutput => "admission.output",
            Self::ConfigurationLoad => "configuration.load",
            Self::PlanCompile => "plan.compile",
            Self::ReaderPrepare => "reader.prepare",
            Self::CheckEvaluate => "check.evaluate",
            Self::InventorySelect => "inventory.select",
            Self::InventoryTests => "inventory.tests",
            Self::InventoryTodos => "inventory.todos",
            Self::InventoryLegacy => "inventory.legacy",
            Self::InventoryClaims => "inventory.claims",
            Self::InventoryConstants => "inventory.constants",
            Self::CodeHarvest => "code.harvest",
            Self::LabelsRead => "labels.read",
            Self::LabelsAnalyze => "labels.analyze",
            Self::LabelsReach => "labels.reach",
            Self::LabelsHarvest => "labels.harvest",
            Self::LabelsResolve => "labels.resolve",
            Self::LabelsTrack => "labels.track",
            Self::CoverageEvaluate => "coverage.evaluate",
            Self::IndexesCheck => "indexes.check",
            Self::MatricesPlan => "matrices.plan",
            Self::MatricesCheck => "matrices.check",
            Self::AssembliesCheck => "assemblies.check",
            Self::MigrationsCheck => "migrations.check",
            Self::LayersCheck => "layers.check",
            Self::ConfigurationCheck => "configuration.check",
            Self::DependenciesCheck => "dependencies.check",
            Self::SpdxCheck => "spdx.check",
            Self::InterchangeCheck => "interchange.check",
            Self::NamesCheck => "names.check",
            Self::ReferencesCheck => "references.check",
            Self::FindingsCollect => "findings.collect",
            Self::PublicSetCheck => "public-set.check",
            Self::FindingsAttribute => "findings.attribute",
            Self::ResultConstruct => "result.construct",
            Self::ResultPublish => "result.publish",
        }
    }

    const fn mode(self) -> StageMode {
        match self {
            Self::StartupIdentity
            | Self::ConfigurationLoad
            | Self::ReaderPrepare
            | Self::CodeHarvest
            | Self::LabelsRead => StageMode::Read,
            Self::AdmissionArguments | Self::AdmissionSetup | Self::AdmissionOutput => {
                StageMode::Admit
            }
            Self::ResultPublish => StageMode::Publish,
            Self::InventoryTests
            | Self::InventoryTodos
            | Self::InventoryLegacy
            | Self::InventoryClaims
            | Self::InventoryConstants
            | Self::IndexesCheck
            | Self::MatricesCheck
            | Self::AssembliesCheck
            | Self::MigrationsCheck
            | Self::LayersCheck
            | Self::ConfigurationCheck
            | Self::DependenciesCheck
            | Self::SpdxCheck
            | Self::InterchangeCheck
            | Self::NamesCheck
            | Self::ReferencesCheck
            | Self::PublicSetCheck => StageMode::Verify,
            _ => StageMode::Evaluate,
        }
    }

    const fn checks_run(self) -> bool {
        matches!(
            self,
            Self::InventoryTests
                | Self::InventoryTodos
                | Self::InventoryLegacy
                | Self::InventoryClaims
                | Self::InventoryConstants
                | Self::LabelsAnalyze
                | Self::IndexesCheck
                | Self::MatricesCheck
                | Self::AssembliesCheck
                | Self::MigrationsCheck
                | Self::LayersCheck
                | Self::DependenciesCheck
                | Self::SpdxCheck
                | Self::InterchangeCheck
                | Self::NamesCheck
                | Self::ReferencesCheck
                | Self::PublicSetCheck
        )
    }
}

/// Attribution is resolved when a stage enters, before copying any token.
#[derive(Clone, Copy, Default)]
pub enum Dimension<'a> {
    #[default]
    Inherit,
    Clear,
    Name(&'a str),
}

/// Policy and owner attribution for a stage.
#[derive(Clone, Copy, Default)]
pub struct Attribution<'a> {
    pub policy: Dimension<'a>,
    pub owner: Dimension<'a>,
}

impl Attribution<'_> {
    #[must_use]
    pub const fn clear() -> Self {
        Self {
            policy: Dimension::Clear,
            owner: Dimension::Clear,
        }
    }
}

/// A captured value with independent observation data.
pub struct Recorded<T> {
    pub value: T,
    pub observation: OperationObservation,
}

/// Handle to the active root. It cannot cross threads.
pub struct OperationScope {
    collector: Rc<RefCell<Collector>>,
    refused: Cell<Option<FailureClass>>,
    _local: PhantomData<Rc<()>>,
}

impl OperationScope {
    /// Mark a precondition or publication refusal without changing the result.
    pub fn refuse(&self, class: FailureClass) {
        self.refused.set(Some(class));
    }

    #[doc(hidden)]
    pub fn admitted(&self, operation: Operation, output: Output) {
        let mut state = self.collector.borrow_mut();
        state.observation.operation = operation;
        state.observation.output = output;
        state.observation.stages[0].name.clear();
        state.observation.stages[0].name.push_str(operation.name());
    }

    #[doc(hidden)]
    pub fn finish_cli(&self, exit_code: u8, publication: Publication) {
        let mut state = self.collector.borrow_mut();
        state.observation.exit_code = Some(exit_code);
        state.observation.publication = publication;
    }

    #[doc(hidden)]
    pub fn finish_check(&self, exit_code: u8) {
        let mut state = self.collector.borrow_mut();
        state.observation.exit_code = Some(exit_code);
        let published = state
            .observation
            .stages
            .iter()
            .any(|row| row.name == StageId::ResultPublish.name());
        state.observation.publication = if published && matches!(exit_code, 0 | 3) {
            Publication::Complete
        } else if published && exit_code == 1 {
            Publication::Failed
        } else {
            Publication::NotAttempted
        };
        if let Some(class) = state
            .observation
            .stages
            .iter()
            .rev()
            .find_map(|row| row.failure_class)
        {
            self.refused.set(Some(class));
        }
    }

    #[doc(hidden)]
    pub fn enable_progress(&self) {
        self.collector.borrow_mut().progress_enabled = true;
    }
}

/// Handle to an entered stage. It cannot cross threads.
pub struct StageScope {
    refused: Cell<Option<FailureClass>>,
    _local: PhantomData<Rc<()>>,
}

impl StageScope {
    pub fn refuse(&self, class: FailureClass) {
        self.refused.set(Some(class));
    }
}

struct Collector {
    observation: OperationObservation,
    current: usize,
    depth: usize,
    suppressed: usize,
    coarse_rows: usize,
    detail_rows: usize,
    coarse_bytes: usize,
    detail_bytes: usize,
    coarse_seen: BTreeSet<StageId>,
    progress_enabled: bool,
    progress_sent: BTreeSet<String>,
}

struct StageGuard {
    collector: Rc<RefCell<Collector>>,
    previous: usize,
    row: Option<usize>,
    start: Instant,
    refused: Cell<Option<FailureClass>>,
    coarse: bool,
    closed: bool,
}

type ProgressEvent = (String, Option<String>, Option<String>, u64, StageOutcome);

fn mark_saturated(state: &mut Collector, mut row: usize) {
    loop {
        let entry = &mut state.observation.stages[row];
        entry.saturated = true;
        let Some(parent) = entry.parent else {
            break;
        };
        row = parent;
    }
}

fn charge_count(state: &mut Collector, row: usize, counter: WorkCounter, amount: u64) {
    let value = state.observation.stages[row]
        .counts
        .entry(counter)
        .or_default();
    let (sum, saturated) = value.overflowing_add(amount);
    *value = if saturated { u64::MAX } else { sum };
    if saturated {
        mark_saturated(state, row);
    }
}

impl StageGuard {
    fn close(&mut self) -> Option<ProgressEvent> {
        if self.closed {
            return None;
        }
        let mut state = self.collector.try_borrow_mut().ok()?;
        self.closed = true;
        let outcome = if std::thread::panicking() {
            StageOutcome::Unwound
        } else if self.refused.get().is_some() {
            StageOutcome::Refused
        } else {
            StageOutcome::Completed
        };
        let mut progress = None;
        if let Some(row) = self.row {
            let elapsed = self.start.elapsed().as_nanos();
            let elapsed_ns = {
                let entry = &mut state.observation.stages[row];
                entry.elapsed_ns = nanos(elapsed);
                entry.outcome = outcome;
                entry.failure_class = self.refused.get();
                entry.elapsed_ns
            };
            if elapsed > u128::from(u64::MAX) {
                mark_saturated(&mut state, row);
            }
            if self.coarse
                && state.progress_enabled
                && state.progress_sent.len() < 63
                && !std::thread::panicking()
            {
                let entry = &state.observation.stages[row];
                let (name, policy, owner) = (
                    entry.name.clone(),
                    entry.policy.clone(),
                    entry.owner.clone(),
                );
                if state.progress_sent.insert(name.clone()) {
                    progress = Some((name, policy, owner, elapsed_ns, outcome));
                }
            }
        } else {
            let ancestor = &mut state.observation.stages[self.previous];
            let (sum, saturated) = ancestor.lost_outcomes.unwrap_or(0).overflowing_add(1);
            ancestor.lost_outcomes = Some(if saturated { u64::MAX } else { sum });
            if saturated {
                mark_saturated(&mut state, self.previous);
            }
        }
        state.depth -= 1;
        if self.row.is_none() {
            state.suppressed -= 1;
        }
        state.current = self.previous;
        progress
    }
}

impl Drop for StageGuard {
    fn drop(&mut self) {
        let _ignored = self.close();
    }
}

fn nanos(value: u128) -> u64 {
    u64::try_from(value).unwrap_or(u64::MAX)
}

fn valid_dimension(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

fn dimension(
    selected: Dimension<'_>,
    previous: Option<&str>,
    observation: &mut OperationObservation,
) -> Option<String> {
    match selected {
        Dimension::Inherit => previous.map(str::to_owned),
        Dimension::Clear => None,
        Dimension::Name(name) if valid_dimension(name) => Some(name.to_owned()),
        Dimension::Name(_) => {
            let (sum, saturated) = observation.loss.dimensions.overflowing_add(1);
            observation.loss.dimensions = if saturated { u64::MAX } else { sum };
            if saturated {
                observation.stages[0].saturated = true;
            }
            observation.detail_complete = false;
            observation.loss.add_limit(Limit::Dimensions);
            None
        }
    }
}

fn new_observation(entry: Entry) -> OperationObservation {
    let operation = if entry == Entry::Cli {
        Operation::Unadmitted
    } else {
        Operation::Check
    };
    let mut counter_scope = BTreeMap::new();
    counter_scope.insert(
        WorkCounter::ArtifactReadAttempts,
        "startup.identity".to_owned(),
    );
    counter_scope.insert(
        WorkCounter::ArtifactBytesRead,
        "startup.identity".to_owned(),
    );
    for counter in [
        WorkCounter::ReadAttempts,
        WorkCounter::FilesRead,
        WorkCounter::BytesRead,
        WorkCounter::ReadFailures,
    ] {
        counter_scope.insert(counter, "labels.read".to_owned());
    }
    counter_scope.insert(WorkCounter::ChecksRun, "listed-evaluators".to_owned());
    OperationObservation {
        schema: 1,
        operation,
        coverage: Coverage {
            entry,
            end: if entry == Entry::Cli {
                CoverageEnd::SemanticPublication
            } else {
                CoverageEnd::LibraryReturn
            },
            schedule: Schedule::Serial,
            profile: "check-coarse-v1".to_owned(),
        },
        output: Output::None,
        exit_code: None,
        publication: Publication::NotAttempted,
        detail_complete: true,
        counter_scope: CounterScope(counter_scope),
        unmeasured: WorkCounter::UNMEASURED.to_vec(),
        loss: Loss::default(),
        stages: vec![StageObservation::root(operation.name())],
    }
}

/// Capture a computation without changing its returned value or error.
pub fn record_operation<T>(entry: Entry, body: impl FnOnce(&OperationScope) -> T) -> Recorded<T> {
    record_operation_at(entry, Instant::now(), body)
}

/// CLI entry uses its earliest application-owned clock sample.
#[doc(hidden)]
pub fn record_operation_at<T>(
    entry: Entry,
    start: Instant,
    body: impl FnOnce(&OperationScope) -> T,
) -> Recorded<T> {
    struct Restore(Option<Rc<RefCell<Collector>>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            ACTIVE.with(|active| {
                active.replace(self.0.take());
            });
        }
    }
    let state = Rc::new(RefCell::new(Collector {
        observation: new_observation(entry),
        current: 0,
        depth: 0,
        suppressed: 0,
        coarse_rows: 1,
        detail_rows: 0,
        coarse_bytes: ROW_RESERVATION,
        detail_bytes: 0,
        coarse_seen: BTreeSet::new(),
        progress_enabled: false,
        progress_sent: BTreeSet::new(),
    }));
    let previous = ACTIVE.with(|active| active.replace(Some(Rc::clone(&state))));
    let restore = Restore(previous);
    let scope = OperationScope {
        collector: Rc::clone(&state),
        refused: Cell::new(None),
        _local: PhantomData,
    };
    let value = body(&scope);
    {
        let mut state = state.borrow_mut();
        let root = &mut state.observation.stages[0];
        let elapsed = start.elapsed().as_nanos();
        root.elapsed_ns = nanos(elapsed);
        if elapsed > u128::from(u64::MAX) {
            root.saturated = true;
        }
        if let Some(class) = scope.refused.get() {
            root.outcome = StageOutcome::Refused;
            root.failure_class = Some(class);
        }
    }
    let observation = state.borrow().observation.clone();
    drop(restore);
    Recorded { value, observation }
}

/// Run a stage under the active capture, if any.
#[expect(
    clippy::too_many_lines,
    reason = "entry and suppression share one bounded collector state"
)]
pub fn within_stage<T>(
    stage_id: StageId,
    attribution: Attribution<'_>,
    body: impl FnOnce(&StageScope) -> T,
) -> T {
    let active = ACTIVE.with(|slot| slot.borrow().clone());
    let Some(collector) = active else {
        return body(&StageScope {
            refused: Cell::new(None),
            _local: PhantomData,
        });
    };
    let (previous, row, coarse) = {
        let mut state = collector.borrow_mut();
        let previous = state.current;
        state.depth += 1;
        let coarse = !state.coarse_seen.contains(&stage_id) && state.coarse_rows < COARSE_ROWS;
        let can_store = state.suppressed == 0
            && state.depth < MAX_DEPTH
            && state.observation.stages.len() < MAX_ROWS
            && if coarse {
                state.coarse_bytes + ROW_RESERVATION <= COARSE_BYTES
            } else {
                state.detail_bytes + ROW_RESERVATION <= MAX_REPRESENTATION_BYTES - COARSE_BYTES
                    && state.detail_rows < MAX_ROWS - COARSE_ROWS
            };
        let row = if can_store {
            let prior_policy = state.observation.stages[previous].policy.clone();
            let prior_owner = state.observation.stages[previous].owner.clone();
            let policy = dimension(
                attribution.policy,
                prior_policy.as_deref(),
                &mut state.observation,
            );
            let owner = dimension(
                attribution.owner,
                prior_owner.as_deref(),
                &mut state.observation,
            );
            let mut item = StageObservation::child(previous, stage_id.name(), stage_id.mode());
            item.policy = policy;
            item.owner = owner;
            if stage_id.checks_run() {
                item.counts.insert(WorkCounter::ChecksRun, 1);
            }
            for counter in match stage_id {
                StageId::StartupIdentity => &[
                    WorkCounter::ArtifactReadAttempts,
                    WorkCounter::ArtifactBytesRead,
                ][..],
                StageId::LabelsRead => &[
                    WorkCounter::ReadAttempts,
                    WorkCounter::FilesRead,
                    WorkCounter::BytesRead,
                    WorkCounter::ReadFailures,
                ][..],
                _ => &[][..],
            } {
                item.counts.insert(*counter, 0);
            }
            let row = state.observation.stages.len();
            state.observation.stages.push(item);
            state.current = row;
            if coarse {
                state.coarse_seen.insert(stage_id);
                state.coarse_rows += 1;
                state.coarse_bytes += ROW_RESERVATION;
            } else {
                state.detail_rows += 1;
                state.detail_bytes += ROW_RESERVATION;
            }
            Some(row)
        } else {
            state.suppressed += 1;
            let (sum, saturated) = state.observation.loss.stages.overflowing_add(1);
            state.observation.loss.stages = if saturated { u64::MAX } else { sum };
            if saturated {
                mark_saturated(&mut state, previous);
            }
            if stage_id.checks_run() {
                charge_count(&mut state, previous, WorkCounter::ChecksRun, 1);
            }
            state.observation.stages[previous].counts_collapsed = true;
            state.observation.detail_complete = false;
            let limit = if state.depth >= MAX_DEPTH {
                Limit::Depth
            } else if state.observation.stages.len() >= MAX_ROWS {
                Limit::Entries
            } else {
                Limit::Bytes
            };
            state.observation.loss.add_limit(limit);
            None
        };
        (previous, row, coarse)
    };
    let guard = StageGuard {
        collector,
        previous,
        row,
        start: Instant::now(),
        refused: Cell::new(None),
        coarse: row.is_some() && coarse,
        closed: false,
    };
    let scope = StageScope {
        refused: Cell::new(None),
        _local: PhantomData,
    };
    let value = body(&scope);
    guard.refused.set(scope.refused.get());
    let mut guard = guard;
    let progress = guard.close();
    drop(guard);
    if let Some((name, policy, owner, elapsed_ns, outcome)) = progress {
        tracing::info!(
            target: "superloop_lint::observation",
            stage = %name,
            policy = policy.as_deref(),
            owner = owner.as_deref(),
            elapsed_ns,
            outcome = outcome.wire(),
            "stage_complete"
        );
    }
    value
}

/// Mark a failed operation without requiring either value or error to clone.
///
/// # Errors
/// Returns the measured operation's original error unchanged.
pub fn within_result<T, E>(
    stage: StageId,
    attribution: Attribution<'_>,
    failure: FailureClass,
    body: impl FnOnce() -> Result<T, E>,
) -> Result<T, E> {
    within_stage(stage, attribution, |scope| {
        let result = body();
        if result.is_err() {
            scope.refuse(failure);
        }
        result
    })
}

/// Charge observed work once, to the nearest retained stage.
pub fn add_work(counter: WorkCounter, amount: u64) {
    ACTIVE.with(|active| {
        let Some(collector) = active.borrow().clone() else {
            return;
        };
        let Ok(mut state) = collector.try_borrow_mut() else {
            return;
        };
        let current = state.current;
        let suppressed = state.suppressed != 0;
        charge_count(&mut state, current, counter, amount);
        if suppressed {
            state.observation.stages[current].counts_collapsed = true;
        }
    });
}
