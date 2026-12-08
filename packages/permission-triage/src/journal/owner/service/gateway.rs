//! Gateway claim, result, and waiter transitions on a named checked row.

use super::*;

pub(super) fn stage(
    stage: &mut OwnerStage<'_, '_>,
    command: &ValidatedServiceCommand,
    before: Option<&CheckedRequest>,
) -> Result<StagedServiceAnswer, Error> {
    let prior = before.ok_or_else(|| Error::new("requests-unknown-id", command.id()))?;
    let before_request = checked_request(prior)?;
    if before_request.id != command.id() || before_request.kind != "gateway-proposal" {
        return Err(Error::new("requests-kind", command.id()));
    }
    let (next, answer) = propose(&before_request, command)?;
    if next != before_request {
        stage.stage_current(Some(prior), &next, None)?;
    }
    Ok(answer)
}

pub(super) fn propose(
    before: &Request,
    command: &ValidatedServiceCommand,
) -> Result<(Request, StagedServiceAnswer), Error> {
    let mut next = before.clone();
    let answer = match command.action() {
        ServiceAction::GatewayClaim => {
            let claim = command
                .claim()
                .ok_or_else(|| failure("service claim absent"))?;
            StagedServiceAnswer::claimed(next.claim_service(claim)?)
        }
        ServiceAction::GatewayComplete => {
            let claim = command
                .claim()
                .ok_or_else(|| failure("service claim absent"))?;
            let result = command
                .result()
                .ok_or_else(|| failure("service result absent"))?;
            next.complete_service(claim, result.clone())?;
            StagedServiceAnswer::completed()
        }
        ServiceAction::GatewayWithdraw => {
            next.mark_waiter_gone();
            StagedServiceAnswer::waiter_gone()
        }
        _ => return Err(failure("gateway service command unavailable")),
    };
    Ok((next, answer))
}
