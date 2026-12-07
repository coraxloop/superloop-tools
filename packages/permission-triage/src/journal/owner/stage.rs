//! A borrowed, named-row stage for the permission owner's mutation.

use super::*;

struct ServiceTarget {
    id: String,
    before: Value,
    expected: Request,
    changed: bool,
    newly_acquired: bool,
    result: ServiceResult,
    staged: bool,
}

/// A checked request mutation borrowed from the permission owner. A service
/// stager can name a transition, but cannot reach the mutation or commit it.
pub struct OwnerStage<'stage, 'store> {
    write: &'stage mut Mutation<'store>,
    operation_id: &'stage str,
    named: Vec<String>,
    outcomes: Vec<Value>,
    service_target: Option<ServiceTarget>,
    failed: bool,
}

impl<'stage, 'store> OwnerStage<'stage, 'store> {
    pub(super) const fn new(
        write: &'stage mut Mutation<'store>,
        operation_id: &'stage str,
    ) -> Self {
        Self {
            write,
            operation_id,
            named: Vec::new(),
            outcomes: Vec::new(),
            service_target: None,
            failed: false,
        }
    }

    pub(super) fn finish(self) -> (Vec<String>, Vec<Value>) {
        (self.named, self.outcomes)
    }

    pub(super) fn has_staged(&self, id: &str) -> bool {
        self.named.iter().any(|named| named == id)
    }

    /// Read one checked current request under this mutation's exclusion.
    ///
    /// # Errors
    /// Refuses damaged stored state or a failed indexed read.
    pub(crate) fn request(&self, id: &str) -> Result<Option<CheckedRequest>, Error> {
        self.write.request(id)
    }

    /// Compare a named complete current-row preimage before staging.
    ///
    /// # Errors
    /// Refuses a stale preimage or damaged stored state.
    pub(crate) fn preimage(
        &self,
        id: &str,
        expected: Option<&Value>,
    ) -> Result<Option<CheckedRequest>, Error> {
        checked_preimage(self.write, id, expected)
    }

    pub(super) fn review_id_occupied(&self, id: &str, review_id: &str) -> Result<bool, Error> {
        let key = Key::new(
            Table::ReviewIds,
            vec![
                Field::String(id.to_owned()),
                Field::String(review_id.to_owned()),
            ],
        )?;
        Ok(self.write.checked_row(&key)?.is_some())
    }

    pub(super) fn complete_request_result(
        &self,
        request: &Request,
        ordinal: u64,
    ) -> Result<Value, Error> {
        super::complete_request_result(self.write, request, ordinal)
    }

    pub(super) fn stage_decided(
        &mut self,
        before: &CheckedRequest,
        next: &Request,
        caller: &CallerRole,
    ) -> Result<u64, Error> {
        let ordinal = super::stage_decided(self.write, before, next, self.operation_id, caller)
            .inspect_err(|_| self.failed = true)?;
        self.record(next, ordinal);
        Ok(ordinal)
    }

    fn record(&mut self, next: &Request, ordinal: u64) {
        self.named.push(next.id.clone());
        self.outcomes
            .push(json!({"request_id":next.id,"ordinal":ordinal}));
    }

    /// Stage only the service command's named row and the transition calculated
    /// from its checked prior value. An unchanged retry stages no history row.
    ///
    /// # Errors
    /// Refuses a different row, a substituted prior value or a proposed
    /// transition that differs from request-core's own transition.
    pub(crate) fn stage_current(
        &mut self,
        before: Option<&CheckedRequest>,
        next: &Request,
        journal_event: Option<&Value>,
    ) -> Result<u64, Error> {
        let result = self.stage_current_inner(before, next, journal_event);
        if result.is_err() {
            self.failed = true;
        }
        result
    }

    fn stage_current_inner(
        &mut self,
        before: Option<&CheckedRequest>,
        next: &Request,
        journal_event: Option<&Value>,
    ) -> Result<u64, Error> {
        if let Some(target) = self.service_target.as_mut() {
            if target.staged
                || before.is_none_or(|row| row.current != target.before)
                || next.id != target.id
                || next != &target.expected
                || !target.changed
                || journal_event.is_some()
            {
                return Err(Error::new(
                    "request-store-conflict",
                    "service stage differs from checked transition",
                ));
            }
            target.staged = true;
        }
        let ordinal =
            stage_current_change(self.write, before, next, self.operation_id, journal_event)?;
        self.record(next, ordinal);
        Ok(ordinal)
    }

    /// Ask the separately owned service module to stage one validated command.
    /// Its provisional claim result cannot determine fresh admission.
    ///
    /// # Errors
    /// Refuses unavailable door validation, a wrong transition, a missing
    /// changed row or an unnecessary unchanged-row rewrite.
    pub(crate) fn stage_service(
        &mut self,
        stager: &impl ServiceStager,
        command: &ValidatedServiceCommand,
        before: Option<&CheckedRequest>,
    ) -> Result<StagedServiceAnswer, Error> {
        service_staging_available(command.action())?;
        let prior = before.ok_or_else(|| Error::new("requests-unknown-id", command.id()))?;
        let mut expected = checked_request(prior)?;
        if expected.id != command.id() || expected.kind != command.action().kind() {
            return Err(Error::new("requests-kind", command.id()));
        }
        let result = match command.action() {
            ServiceAction::GatewayClaim | ServiceAction::DoorClaim => ServiceResult::Claimed(
                expected.claim_service(
                    command
                        .claim()
                        .ok_or_else(|| failure("service claim absent"))?,
                )?,
            ),
            ServiceAction::GatewayComplete | ServiceAction::DoorEffect => {
                expected.complete_service(
                    command
                        .claim()
                        .ok_or_else(|| failure("service claim absent"))?,
                    command
                        .result()
                        .ok_or_else(|| failure("service result absent"))?
                        .clone(),
                )?;
                ServiceResult::Completed
            }
            ServiceAction::GatewayWithdraw | ServiceAction::DoorWithdraw => {
                expected.mark_waiter_gone();
                ServiceResult::WaiterGone
            }
            ServiceAction::DoorReply => return Err(failure("door reply staging unavailable")),
        };
        let changed = expected != checked_request(prior)?;
        let newly_acquired = matches!(result, ServiceResult::Claimed(true));
        self.service_target = Some(ServiceTarget {
            id: command.id().to_owned(),
            before: prior.current.clone(),
            expected,
            changed,
            newly_acquired,
            result,
            staged: false,
        });
        let staged_from = self.named.len();
        let proposed = stager.stage_service(self, command, before)?;
        if self.failed {
            return Err(Error::new(
                "request-store-conflict",
                "service stage suppressed a staging refusal",
            ));
        }
        let target = self
            .service_target
            .take()
            .ok_or_else(|| failure("service target absent"))?;
        let mut staged_rows = self.named.iter().skip(staged_from);
        let named_row_matches = if target.changed {
            staged_rows.next().is_some_and(|id| id == command.id()) && staged_rows.next().is_none()
        } else {
            staged_rows.next().is_none()
        };
        if !named_row_matches || target.changed != target.staged || proposed.result != target.result
        {
            return Err(Error::new(
                "request-store-conflict",
                "service stage differs from checked transition",
            ));
        }
        Ok(StagedServiceAnswer {
            result: target.result,
            newly_acquired: target.newly_acquired,
        })
    }

    /// Select and consume one eligible approval while this owner stage holds
    /// the mutation. An empty selection leaves the stage and outcome untouched.
    ///
    /// # Errors
    /// Refuses damaged reached evidence or a failed correlated write.
    pub(super) fn consume_approval(
        &mut self,
        request: &super::super::ApprovalRequest<'_>,
    ) -> Result<Option<String>, Error> {
        let result = self.consume_approval_inner(request);
        if result.is_err() {
            self.failed = true;
        }
        result
    }

    fn consume_approval_inner(
        &mut self,
        request: &super::super::ApprovalRequest<'_>,
    ) -> Result<Option<String>, Error> {
        let prefix = approval_match_prefix(request)?;
        let loop_name = request
            .role()
            .loop_name()
            .ok_or_else(|| failure("approval request has no loop name"))?;
        let Some(selected) = self.write.select_approval(&prefix, |candidate| {
            approval_candidate(candidate, request, loop_name)
        })?
        else {
            return Ok(None);
        };
        let source = approval_journal(selected.source())?;
        let event_id = selected.correlation().event_id.clone();
        let request_id = selected.correlation().canonical_request_id.clone();
        let before = self
            .write
            .request(&request_id)?
            .ok_or_else(|| Error::new("request-store-integrity", "approval request absent"))?;
        if before.current != *selected.current() {
            return Err(Error::new(
                "request-store-integrity",
                "approval current row changed during selection",
            ));
        }
        let next = checked_request(&before)?;
        let consumption =
            super::super::approval_consumed_value(source, request).map_err(failure)?;
        self.write
            .change_approval(selected.key(), Some(selected.value()), None)?;
        stage_current_change(
            self.write,
            Some(&before),
            &next,
            self.operation_id,
            Some(&consumption),
        )?;
        let after = self
            .write
            .request(&request_id)?
            .ok_or_else(|| Error::new("request-store-integrity", "approval request absent"))?;
        let verdict = super::super::escalation_value(request.verdict()).map_err(failure)?;
        let ordinal = stage_current_change(
            self.write,
            Some(&after),
            &next,
            self.operation_id,
            Some(&verdict),
        )?;
        self.record(&next, ordinal);
        Ok(Some(event_id))
    }
}
