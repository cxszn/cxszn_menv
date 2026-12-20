use super::*;
use cxszn_menv_domain::{PhpExtensionAction, PhpExtensionBinding, PhpSite};
use cxszn_menv_ports::PhpExtensionStore;

impl ChangePlan {
    pub(super) fn extension_binding(&self) -> Result<&PhpExtensionBinding, ApplicationError> {
        if self.request.action != ChangeAction::ManagePhpExtension
            || !self.requires_confirmation
            || self.backup_source.is_some()
            || self.ini_save.is_some()
            || self.php_commands.is_some()
            || self.php_files.is_some()
            || self.php_upgrade.is_some()
            || self.php_site.is_some()
        {
            return Err(ApplicationError::PlanTampered);
        }
        self.php_extension
            .as_ref()
            .ok_or(ApplicationError::PlanTampered)
    }
}

impl<S: EnvironmentStore, P: UserPathStore> Orchestrator<S, P> {
    fn extension_runtime<'a>(
        &self,
        snapshot: &'a EnvironmentSnapshot,
        id: &RuntimeId,
    ) -> Result<&'a RuntimeRecord, ApplicationError> {
        let runtime = snapshot
            .runtimes
            .iter()
            .find(|runtime| &runtime.id == id)
            .ok_or(ApplicationError::RuntimeNotFound)?;
        if runtime.family != RuntimeFamily::Php
            || !matches!(
                (&runtime.ownership, &runtime.availability),
                (Ownership::Managed, Availability::Managed)
                    | (Ownership::Manual, Availability::Manual)
            )
            || self.is_app_owned_php_shim(runtime)
        {
            return Err(ApplicationError::UnsupportedChangeAction);
        }
        if RuntimeId::windows_php(&runtime.executable_path)
            .as_ref()
            .ok()
            != Some(id)
        {
            return Err(ApplicationError::StateChanged);
        }
        if snapshot
            .operations
            .iter()
            .any(|op| &op.runtime_id == id && op.php_cleanup.is_some())
        {
            return Err(ApplicationError::OperationBusy);
        }
        Ok(runtime)
    }

    pub fn php_extension_runtime(
        &self,
        id: &RuntimeId,
    ) -> Result<(RuntimeRecord, Vec<PhpSite>), ApplicationError> {
        let snapshot = self.store.load()?;
        let runtime = self.extension_runtime(&snapshot, id)?;
        Ok((runtime.clone(), snapshot.php_sites))
    }

    fn inspect_php_extension<'a>(
        &self,
        snapshot: &'a EnvironmentSnapshot,
        request: &ChangeRequest,
        action: PhpExtensionAction,
        artifact_id: &str,
        external_confirmed: bool,
        files: &dyn PhpExtensionStore,
    ) -> Result<(&'a RuntimeRecord, PhpExtensionBinding), ApplicationError> {
        if request.action != ChangeAction::ManagePhpExtension
            || request.family != RuntimeFamily::Php
            || request.target_runtime_id.is_some()
            || artifact_id.trim().is_empty()
        {
            return Err(ApplicationError::UnsupportedChangeAction);
        }
        let id = request
            .runtime_id
            .as_ref()
            .ok_or(ApplicationError::MissingRuntimeId)?;
        let runtime = self.extension_runtime(snapshot, id)?;
        let manual = runtime.ownership == Ownership::Manual;
        if manual && !external_confirmed {
            return Err(ApplicationError::ConfirmationRequired);
        }
        if !manual
            && !php_files::installation_history(snapshot, id).0
            && !files.has_install_journal(runtime)?
        {
            return Err(PortError::InvalidPath("无法确认该 PHP 的托管安装记录".into()).into());
        }
        let binding = files.inspect(runtime, &snapshot.php_sites, action, artifact_id)?;
        let executable = normalize_runtime_path(&runtime.executable_path);
        let root = executable
            .strip_suffix(r"\php.exe")
            .ok_or(ApplicationError::StateChanged)?;
        let dll = normalize_runtime_path(&binding.dll_path);
        let valid_target = if binding.name == "imagick" {
            dll == format!(r"{root}\ext\menv-imagick\php_imagick.dll")
                && binding.runtime_file_count == Some(169)
                && binding.root_file_count == Some(27)
                && binding.bundle_sha256.as_ref().is_some_and(|hash| {
                    hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())
                })
        } else {
            binding.runtime_file_count.is_none()
                && binding.root_file_count.is_none()
                && binding.bundle_sha256.is_none()
                && dll
                    .strip_prefix(&format!(r"{root}\ext\"))
                    .is_some_and(|name| name.ends_with(".dll") && !name.contains(['\\', ':']))
        };
        if binding.action != action
            || binding.artifact_id != artifact_id
            || binding.manual != manual
            || binding.source_identity.is_empty()
            || binding.sha256.len() != 64
            || !binding.sha256.bytes().all(|b| b.is_ascii_hexdigit())
            || !valid_target
        {
            return Err(ApplicationError::StateChanged);
        }
        Ok((runtime, binding))
    }

    pub fn plan_php_extension(
        &self,
        request: ChangeRequest,
        action: PhpExtensionAction,
        artifact_id: &str,
        external_confirmed: bool,
        files: &dyn PhpExtensionStore,
    ) -> Result<ChangePlan, ApplicationError> {
        if request.idempotency_key.trim().is_empty() {
            return Err(ApplicationError::MissingIdempotencyKey);
        }
        if request.actor.trim().is_empty() {
            return Err(ApplicationError::MissingActor);
        }
        let snapshot = self.store.load()?;
        let (_, binding) = self.inspect_php_extension(
            &snapshot,
            &request,
            action,
            artifact_id,
            external_confirmed,
            files,
        )?;
        let mut plan = Self::build_plan(&snapshot, request, None, None)?;
        plan.php_extension = Some(binding);
        plan.plan_hash = hash_plan(&plan)?;
        Ok(plan)
    }

    fn check_php_extension<'p>(
        &self,
        snapshot: &EnvironmentSnapshot,
        plan: &'p ChangePlan,
        files: &dyn PhpExtensionStore,
    ) -> Result<(RuntimeRecord, &'p PhpExtensionBinding), ApplicationError> {
        let approved = plan.extension_binding()?;
        if plan.plan_hash != hash_plan(plan)? {
            return Err(ApplicationError::PlanTampered);
        }
        if plan.snapshot_hash != hash_snapshot(snapshot)? {
            return Err(ApplicationError::StateChanged);
        }
        let (runtime, current) = self.inspect_php_extension(
            snapshot,
            &plan.request,
            approved.action,
            &approved.artifact_id,
            approved.manual,
            files,
        )?;
        if &current != approved {
            return Err(ApplicationError::StateChanged);
        }
        Ok((runtime.clone(), approved))
    }

    pub fn validate_php_extension_approval(
        &self,
        plan: &ChangePlan,
        files: &dyn PhpExtensionStore,
    ) -> Result<(), ApplicationError> {
        self.check_php_extension(&self.store.load()?, plan, files)?;
        Ok(())
    }

    /// Hold the native operation lock through inspection, file publication and audit.
    pub fn apply_php_extension(
        &self,
        plan: &ChangePlan,
        token: Option<&ConfirmationToken>,
        files: &dyn PhpExtensionStore,
    ) -> Result<OperationReceipt, ApplicationError> {
        if plan.request.action != ChangeAction::ManagePhpExtension {
            return Err(ApplicationError::UnsupportedChangeAction);
        }
        let (mut snapshot, replay) = self.prepare_change(plan, token)?;
        if let Some(receipt) = replay {
            return Ok(receipt);
        }
        let (runtime, binding) = self.check_php_extension(&snapshot, plan, files)?;
        let operation_id = Uuid::new_v4().to_string();
        update_snapshot_after_change(
            &mut snapshot,
            &plan.request,
            operation_id.clone(),
            EnvironmentChangeAction::ManagePhpExtension,
            plan.plan_id.clone(),
            unix_epoch_iso(now_epoch_seconds()),
            plan.plan_hash.clone(),
        )?;
        self.validate_confirmation_token(plan, token)?;
        let mut committed = false;
        files.apply(
            &runtime,
            &snapshot.php_sites,
            binding,
            &plan.plan_id,
            &mut || {
                self.store.save(&snapshot)?;
                committed = true;
                Ok(())
            },
        )?;
        if !committed {
            return Err(PortError::Platform("PHP 扩展变更未提交".into()).into());
        }
        Ok(OperationReceipt {
            operation_id,
            status: OperationStatus::Succeeded,
        })
    }
}
