//! Domain transitions staged inside the permission owner's mutation.

use super::*;

pub(super) mod door;
mod gateway;

#[cfg(test)]
mod tests;

/// Stages checked gateway transitions without owning a transaction or effect.
#[allow(dead_code)] // The owner wires this stager into its service entry separately.
pub(super) struct GatewayService;

impl ServiceStager for GatewayService {
    fn stage_service(
        &self,
        stage: &mut OwnerStage<'_, '_>,
        command: &ValidatedServiceCommand,
        before: Option<&CheckedRequest>,
    ) -> Result<StagedServiceAnswer, Error> {
        gateway::stage(stage, command, before)
    }
}
