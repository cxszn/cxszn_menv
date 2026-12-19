use super::*;
use cxszn_menv_core::application::PhpFileChange;
use cxszn_menv_core::domain::{
    Activation, EnvironmentChangeAction, OperationStatus, Ownership, RuntimeFamily,
};
use cxszn_menv_core::windows::install::{
    check_php_install_destination, InstallError, PhpArtifactInstallSpec,
};
use cxszn_menv_core::windows::{catalog, PhpCatalogDocument, SqliteEnvironmentStore};

pub(super) struct InstallPlanCatalog {
    pub catalog: PhpCatalogDocument,
    pub data_root: PathBuf,
    pub client_root: PathBuf,
}

impl InstallPlanCatalog {
    pub(super) fn current() -> Result<Self, ApplicationError> {
        Ok(Self {
            catalog: catalog::embedded_php_catalog().map_err(catalog_error)?,
            data_root: current_data_root()?,
            client_root: catalog::client_directory()?,
        })
    }

    pub(super) fn spec(
        &self,
        artifact_id: &str,
    ) -> Result<PhpArtifactInstallSpec, ApplicationError> {
        catalog::create_client_php_install_spec(
            &self.catalog,
            artifact_id,
            &self.data_root,
            &self.client_root,
        )
        .map_err(catalog_error)
    }

    pub(super) fn validate(&self, record: &PhpInstallPlanRecord) -> Result<(), ApplicationError> {
        let artifact = self
            .catalog
            .artifacts
            .iter()
            .find(|artifact| artifact.file_name == record.spec.file_name)
            .ok_or(ApplicationError::PlanTampered)?;
        let expected = self.spec(&artifact.artifact_id)?;
        if expected != record.spec || !has_valid_install_binding(record)? {
            return Err(ApplicationError::PlanTampered);
        }
        Ok(())
    }
}

fn catalog_error(error: catalog::CatalogError) -> ApplicationError {
    ApplicationError::Port(cxszn_menv_core::ports::PortError::Platform(
        error.to_string(),
    ))
}

fn has_valid_install_binding(record: &PhpInstallPlanRecord) -> Result<bool, ApplicationError> {
    let plan = &record.plan;
    Ok(plan.request.action == ChangeAction::Install
        && plan.request.family == RuntimeFamily::Php
        && plan.php_files.as_ref()
            == Some(&PhpFileChange::install(
                record.spec.managed_directory.to_string_lossy().into_owned(),
            ))
        && install_plan_hash(plan, &record.spec)? == plan.plan_hash)
}

fn plan_error(code: &str, message: &str) -> ApplicationError {
    ApplicationError::ArtifactInstallFailed {
        code: code.to_owned(),
        message: message.to_owned(),
        retryable: false,
    }
}

pub(super) fn read_php_install_plans_from_store(
    store: &SqliteEnvironmentStore,
) -> Result<HashMap<String, PhpInstallPlanRecord>, ApplicationError> {
    store
        .load_php_install_plan_rows()?
        .into_iter()
        .map(|(id, payload)| {
            let record: PhpInstallPlanRecord = serde_json::from_str(&payload).map_err(|error| {
                ApplicationError::Serialization(format!("parse PHP install plan: {error}"))
            })?;
            if record.plan.plan_id != id {
                return Err(ApplicationError::PlanTampered);
            }
            // Keep terminal and expired records: their idempotency key must never revive a cancelled plan.
            Ok((id, record))
        })
        .collect()
}

pub(super) fn persist_php_install_plans_in_store(
    store: &SqliteEnvironmentStore,
    plans: &HashMap<String, PhpInstallPlanRecord>,
) -> Result<(), ApplicationError> {
    let rows = plans
        .iter()
        .map(|(id, record)| {
            serde_json::to_string(record)
                .map(|payload| (id.clone(), payload))
                .map_err(|error| ApplicationError::Serialization(error.to_string()))
        })
        .collect::<Result<Vec<_>, _>>()?;
    store
        .save_php_install_plan_rows(&rows)
        .map_err(ApplicationError::Port)
}

pub(super) fn reusable_php_install_plan(
    plans: &HashMap<String, PhpInstallPlanRecord>,
    idempotency_key: &str,
    actor: &str,
    spec: &PhpArtifactInstallSpec,
) -> Result<Option<ChangePlan>, ApplicationError> {
    let matching = plans
        .values()
        .filter(|record| record.plan.request.idempotency_key == idempotency_key);
    if matching
        .clone()
        .any(|record| record.status == PhpInstallPlanStatus::Cancelled)
    {
        return Err(plan_error(
            "PLAN_CANCELLED",
            "PHP install plan was cancelled",
        ));
    }
    let Some(record) = matching.max_by_key(|record| record.plan.expires_at_epoch_seconds) else {
        return Ok(None);
    };
    if record.plan.request.actor != actor
        || &record.spec != spec
        || !has_valid_install_binding(record)?
    {
        return Err(ApplicationError::IdempotencyConflict);
    }
    if record.plan.expires_at_epoch_seconds <= now_epoch_seconds() {
        return Err(ApplicationError::PlanExpired);
    }
    Ok(Some(record.plan.clone()))
}

// The caller holds the user-scoped operation mutex through this read/modify/write.
pub(super) fn cancel_php_install_plan_in_store(
    store: &SqliteEnvironmentStore,
    plan_id: &str,
) -> Result<HashMap<String, PhpInstallPlanRecord>, ApplicationError> {
    let mut plans = read_php_install_plans_from_store(store)?;
    let record = plans
        .get_mut(plan_id)
        .ok_or_else(|| plan_error("PLAN_REQUIRED", "PHP install plan was not found"))?;
    if record.result.is_some() || record.status == PhpInstallPlanStatus::Started {
        return Err(ApplicationError::OperationNotCancellable);
    }
    if record.status != PhpInstallPlanStatus::Cancelled {
        record.status = PhpInstallPlanStatus::Cancelled;
        persist_php_install_plans_in_store(store, &plans)?;
    }
    Ok(plans)
}

// Called only after both installation locks. No download can precede this durable boundary.
pub(super) fn prepare_php_install_apply_in_store(
    store: &SqliteEnvironmentStore,
    plan: &ChangePlan,
    token: Option<&ConfirmationToken>,
    service: &dyn cxszn_menv_core::application::ApplicationService,
    context: &InstallPlanCatalog,
) -> Result<PhpInstallPlanRecord, ApplicationError> {
    let mut plans = read_php_install_plans_from_store(store)?;
    let record = plans
        .get_mut(&plan.plan_id)
        .ok_or_else(|| plan_error("PLAN_REQUIRED", "PHP install plan was not found"))?;
    if record.status == PhpInstallPlanStatus::Cancelled {
        return Err(plan_error(
            "PLAN_CANCELLED",
            "PHP install plan was cancelled",
        ));
    }
    if record.plan != *plan {
        return Err(ApplicationError::PlanTampered);
    }
    context.validate(record)?;
    validate_install_confirmation(plan, token, service)?;
    let snapshot = service.get_environment_state()?;
    let operation = snapshot
        .operations
        .iter()
        .find(|operation| operation.idempotency_key == plan.request.idempotency_key);
    if let Some(operation) = operation {
        if operation.plan_id != plan.plan_id || operation.action != EnvironmentChangeAction::Install
        {
            return Err(ApplicationError::IdempotencyConflict);
        }
        let target = record.spec.managed_directory.join(&record.spec.entrypoint);
        if operation.status != OperationStatus::Succeeded
            || !snapshot.runtimes.iter().any(|runtime| {
                runtime.id == operation.runtime_id
                    && runtime.ownership == Ownership::Managed
                    && runtime
                        .executable_path
                        .eq_ignore_ascii_case(&target.to_string_lossy())
            })
            || !metadata_is_regular_file(&target)
            || cxszn_menv_core::windows::php_ini::ensure_no_reparse(&target, false).is_err()
        {
            return Err(ApplicationError::StateChanged);
        }
        record.result = Some(snapshot);
        return Ok(record.clone());
    }
    if record.result.is_some() || snapshot_hash(&snapshot)? != plan.snapshot_hash {
        return Err(ApplicationError::StateChanged);
    }
    let target = record.spec.managed_directory.join(&record.spec.entrypoint);
    if snapshot.runtimes.iter().any(|runtime| {
        runtime
            .executable_path
            .eq_ignore_ascii_case(&target.to_string_lossy())
            && (runtime.ownership == Ownership::Manual
                || runtime.activation != Activation::Disabled)
    }) {
        return Err(ApplicationError::StateChanged);
    }
    match check_php_install_destination(&record.spec) {
        Ok(()) => {}
        Err(InstallError::ManagedVersionExists)
            if record.status == PhpInstallPlanStatus::Started
                && has_published_install(&record.spec, &plan.plan_id) => {}
        Err(error) => return Err(map_catalog_install_error(error)),
    }
    record.status = PhpInstallPlanStatus::Started;
    let result = record.clone();
    persist_php_install_plans_in_store(store, &plans)?;
    Ok(result)
}
