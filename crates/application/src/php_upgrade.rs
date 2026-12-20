use super::*;
use cxszn_menv_domain::{Architecture, Health, PhpThreadSafety, PhpUpgradeBinding};
use cxszn_menv_ports::PhpUpgradeStore;

pub(super) fn check_migrations(binding: &PhpUpgradeBinding) -> Result<(), ApplicationError> {
    if let Some(blocked) = binding
        .extension_migrations
        .iter()
        .find(|item| item.action == cxszn_menv_domain::PhpExtensionMigrationAction::Block)
    {
        return Err(PortError::InvalidPath(blocked.reason.clone()).into());
    }
    Ok(())
}

fn version(value: &str) -> Result<(u32, u32, u32), ApplicationError> {
    let mut parts = value.split('.');
    let mut number = || parts.next().and_then(|p| p.parse::<u32>().ok());
    match (number(), number(), number(), parts.next()) {
        (Some(a), Some(b), Some(c), None) => Ok((a, b, c)),
        _ => Err(ApplicationError::UnsupportedChangeAction),
    }
}

// Follow directory migrations, but never offer a reinstalled copy as the original backup.
fn rollback_id(snapshot: &EnvironmentSnapshot, current: &RuntimeId) -> Option<RuntimeId> {
    let mut from = current;
    for (index, op) in snapshot.operations.iter().enumerate().rev() {
        if &op.runtime_id != from || op.status != OperationStatus::Succeeded {
            continue;
        }
        match op.action {
            EnvironmentChangeAction::Migrate => from = op.previous_runtime_id.as_ref()?,
            EnvironmentChangeAction::Install | EnvironmentChangeAction::Uninstall => return None,
            EnvironmentChangeAction::Upgrade => {
                let mut old = op.previous_runtime_id.as_ref()?;
                for later in &snapshot.operations[index + 1..] {
                    if later.status != OperationStatus::Succeeded {
                        continue;
                    }
                    if later.action == EnvironmentChangeAction::Migrate
                        && later.previous_runtime_id.as_ref() == Some(old)
                    {
                        old = &later.runtime_id;
                    } else if &later.runtime_id == old
                        && matches!(
                            later.action,
                            EnvironmentChangeAction::Install | EnvironmentChangeAction::Uninstall
                        )
                    {
                        return None;
                    }
                }
                return Some(old.clone());
            }
            _ => {}
        }
    }
    None
}

fn same_build(left: &RuntimeRecord, right: &RuntimeRecord) -> bool {
    right.family == RuntimeFamily::Php
        && right.architecture == left.architecture
        && right.thread_safety == left.thread_safety
}

impl<S: EnvironmentStore, P: UserPathStore> Orchestrator<S, P> {
    fn check_managed_php(
        &self,
        snapshot: &EnvironmentSnapshot,
        runtime: &RuntimeRecord,
        files: &dyn PhpUpgradeStore,
    ) -> Result<(), ApplicationError> {
        if runtime.family != RuntimeFamily::Php
            || runtime.ownership != Ownership::Managed
            || runtime.availability != Availability::Managed
            || runtime.architecture == Architecture::Unknown
            || runtime.thread_safety == PhpThreadSafety::Unknown
            || self.is_app_owned_php_shim(runtime)
            || !matches!(
                runtime.activation,
                Activation::Active | Activation::Disabled
            )
        {
            return Err(ApplicationError::UnsupportedChangeAction);
        }
        if snapshot
            .operations
            .iter()
            .any(|op| op.runtime_id == runtime.id && op.php_cleanup.is_some())
        {
            return Err(ApplicationError::OperationBusy);
        }
        if !php_files::installation_history(snapshot, &runtime.id).0
            && !files.has_install_journal(runtime)?
        {
            return Err(PortError::InvalidPath("无法确认该 PHP 的托管安装记录".into()).into());
        }
        Ok(())
    }

    pub fn plan_php_upgrade(
        &self,
        request: ChangeRequest,
        artifact_id: Option<&str>,
        target_version: Option<&str>,
        files: &dyn PhpUpgradeStore,
    ) -> Result<ChangePlan, ApplicationError> {
        if request.idempotency_key.trim().is_empty() {
            return Err(ApplicationError::MissingIdempotencyKey);
        }
        if request.actor.trim().is_empty() {
            return Err(ApplicationError::MissingActor);
        }
        let snapshot = self.store.load()?;
        let (binding, commands) =
            self.preview_upgrade(&snapshot, &request, artifact_id, target_version, files)?;
        let mut plan = Self::build_plan(&snapshot, request, commands, None)?;
        plan.php_upgrade = Some(binding);
        plan.plan_hash = hash_plan(&plan)?;
        Ok(plan)
    }

    fn preview_upgrade(
        &self,
        snapshot: &EnvironmentSnapshot,
        request: &ChangeRequest,
        artifact_id: Option<&str>,
        target_version: Option<&str>,
        files: &dyn PhpUpgradeStore,
    ) -> Result<(PhpUpgradeBinding, Option<PhpCommandChange>), ApplicationError> {
        if request.family != RuntimeFamily::Php {
            return Err(ApplicationError::RuntimeFamilyMismatch);
        }
        let source = snapshot
            .runtimes
            .iter()
            .find(|r| Some(&r.id) == request.runtime_id.as_ref())
            .ok_or(ApplicationError::RuntimeNotFound)?;
        self.check_managed_php(snapshot, source, files)?;
        let current = source
            .version
            .as_deref()
            .ok_or(ApplicationError::UnsupportedChangeAction)?;
        let (destination, target) = match (
            &request.action,
            artifact_id,
            target_version,
            &request.target_runtime_id,
        ) {
            (ChangeAction::Upgrade, Some(artifact), Some(value), None)
                if !artifact.trim().is_empty() =>
            {
                let mut targets = snapshot.runtimes.iter().filter(|r| {
                    same_build(source, r)
                        && r.version.as_deref() == Some(value)
                        && r.ownership == Ownership::Managed
                });
                let target = targets.next();
                if targets.next().is_some() {
                    return Err(ApplicationError::StateChanged);
                }
                (value, target)
            }
            (ChangeAction::Rollback, None, None, Some(id))
                if rollback_id(snapshot, &source.id).as_ref() == Some(id) =>
            {
                let target = snapshot
                    .runtimes
                    .iter()
                    .find(|r| r.id == *id)
                    .ok_or(ApplicationError::RuntimeNotFound)?;
                (
                    target
                        .version
                        .as_deref()
                        .ok_or(ApplicationError::UnsupportedChangeAction)?,
                    Some(target),
                )
            }
            _ => return Err(ApplicationError::UnsupportedChangeAction),
        };
        let (major, minor, patch) = version(current)?;
        let (a, b, c) = version(destination)?;
        if (major, minor) != (a, b)
            || patch == c
            || (c > patch) != (request.action == ChangeAction::Upgrade)
        {
            return Err(ApplicationError::UnsupportedChangeAction);
        }
        if let Some(target) = target {
            self.check_managed_php(snapshot, target, files)?;
            if !same_build(source, target) || target.activation != Activation::Disabled {
                return Err(ApplicationError::InvalidActivationTransition);
            }
        }
        let binding = files.inspect(source, artifact_id, target)?;
        let id = RuntimeId::windows_php(&binding.target_executable)
            .map_err(|_| PortError::InvalidPath("升级目标路径过长".into()))?;
        if binding.artifact_id.as_deref() != artifact_id
            || binding.source_version != current
            || binding.target_version != destination
            || binding.config_identity.is_empty()
            || binding.target_exists != target.is_some()
            || target.is_some_and(|r| {
                r.id != id
                    || !r
                        .executable_path
                        .eq_ignore_ascii_case(&binding.target_executable)
            })
            || snapshot.runtimes.iter().any(|r| {
                (r.id == id
                    || r.executable_path
                        .eq_ignore_ascii_case(&binding.target_executable))
                    && target.is_none_or(|t| t.id != r.id)
            })
        {
            return Err(ApplicationError::StateChanged);
        }
        let commands = if source.activation == Activation::Active {
            let mut next = snapshot.clone();
            if target.is_none() {
                let mut proposed = source.clone();
                proposed.id = id.clone();
                proposed.version = Some(destination.into());
                proposed.executable_path = binding.target_executable.clone();
                proposed.activation = Activation::Disabled;
                next.runtimes.push(proposed);
            }
            let change = ChangeRequest {
                action: ChangeAction::Enable,
                runtime_id: Some(id),
                target_runtime_id: None,
                ..request.clone()
            };
            let preview = PhpCommandChange::preview(&next, &change, &self.path_store.read()?)?;
            if preview.replaced_runtime_id.as_ref() != Some(&source.id)
                || preview.previous_default_id.as_ref() != Some(&source.id)
                    && preview.default_id != preview.previous_default_id
            {
                return Err(ApplicationError::StateChanged);
            }
            Some(preview)
        } else {
            None
        };
        Ok((binding, commands))
    }

    fn check_upgrade(
        &self,
        snapshot: &EnvironmentSnapshot,
        plan: &ChangePlan,
        files: &dyn PhpUpgradeStore,
    ) -> Result<(), ApplicationError> {
        if !plan.requires_confirmation
            || plan.ini_save.is_some()
            || plan.backup_source.is_some()
            || plan.php_files.is_some()
            || plan.plan_hash != hash_plan(plan)?
        {
            return Err(ApplicationError::PlanTampered);
        }
        if hash_snapshot(snapshot)? != plan.snapshot_hash {
            return Err(ApplicationError::StateChanged);
        }
        let approved = plan
            .php_upgrade
            .as_ref()
            .ok_or(ApplicationError::PlanTampered)?;
        let version = approved
            .artifact_id
            .as_ref()
            .map(|_| approved.target_version.as_str());
        let (binding, commands) = self.preview_upgrade(
            snapshot,
            &plan.request,
            approved.artifact_id.as_deref(),
            version,
            files,
        )?;
        check_migrations(&binding)?;
        if &binding != approved || commands != plan.php_commands {
            return Err(ApplicationError::StateChanged);
        }
        Ok(())
    }

    pub fn validate_php_upgrade_approval(
        &self,
        plan: &ChangePlan,
        files: &dyn PhpUpgradeStore,
    ) -> Result<(), ApplicationError> {
        self.check_upgrade(&self.store.load()?, plan, files)
    }

    pub fn apply_php_upgrade(
        &self,
        plan: &ChangePlan,
        token: Option<&ConfirmationToken>,
        files: &dyn PhpUpgradeStore,
    ) -> Result<OperationReceipt, ApplicationError> {
        if !matches!(
            plan.request.action,
            ChangeAction::Upgrade | ChangeAction::Rollback
        ) {
            return Err(ApplicationError::UnsupportedChangeAction);
        }
        let (mut snapshot, replay) = self.prepare_change(plan, token)?;
        if let Some(receipt) = replay {
            return Ok(receipt);
        }
        self.check_upgrade(&snapshot, plan, files)?;
        let binding = plan
            .php_upgrade
            .as_ref()
            .ok_or(ApplicationError::PlanTampered)?;
        let source = snapshot
            .runtimes
            .iter()
            .find(|r| Some(&r.id) == plan.request.runtime_id.as_ref())
            .cloned()
            .ok_or(ApplicationError::RuntimeNotFound)?;
        let target_id = RuntimeId::windows_php(&binding.target_executable)
            .map_err(|_| ApplicationError::PlanTampered)?;
        let existing = snapshot
            .runtimes
            .iter()
            .find(|r| r.id == target_id)
            .cloned();
        let before = plan
            .php_commands
            .as_ref()
            .map(|_| php_commands::targets(&snapshot))
            .transpose()?;
        let operation_id = Uuid::new_v4().to_string();
        let mut request = plan.request.clone();
        request.target_runtime_id = Some(target_id.clone());
        let action = operation_action(&request.action)?;
        if plan.php_commands.is_some() {
            request.action = ChangeAction::Enable;
        }
        let mut committed = false;
        files.apply(
            &source,
            existing.as_ref(),
            binding,
            &plan.plan_id,
            &mut |verified| {
                if committed
                    || verified.id != target_id
                    || !same_build(&source, &verified)
                    || verified.version.as_deref() != Some(&binding.target_version)
                    || !verified
                        .executable_path
                        .eq_ignore_ascii_case(&binding.target_executable)
                    || verified.ownership != Ownership::Managed
                    || verified.availability != Availability::Managed
                    || verified.health != Health::Healthy
                    || verified.activation != Activation::Disabled
                {
                    return Err(PortError::Platform(
                        "PHP 版本、架构、线程类型或健康检查不符合升级计划".into(),
                    ));
                }
                if let Some(slot) = snapshot.runtimes.iter_mut().find(|r| r.id == target_id) {
                    *slot = verified;
                } else {
                    snapshot.runtimes.push(verified);
                }
                let timestamp = unix_epoch_iso(now_epoch_seconds());
                if let Some(commands) = &plan.php_commands {
                    self.set_php_bindings(&mut snapshot, commands, &timestamp);
                }
                update_snapshot_after_change(
                    &mut snapshot,
                    &request,
                    operation_id.clone(),
                    action.clone(),
                    plan.plan_id.clone(),
                    timestamp,
                    plan.plan_hash.clone(),
                )
                .map_err(|e| PortError::Platform(e.to_string()))?;
                snapshot
                    .operations
                    .last_mut()
                    .expect("just recorded")
                    .previous_runtime_id = Some(source.id.clone());
                if let Some(before) = &before {
                    self.commit_php_bindings(before, &mut snapshot, None)?;
                } else {
                    self.store.save(&snapshot)?;
                }
                committed = true;
                Ok(())
            },
        )?;
        if !committed {
            return Err(PortError::Platform("PHP 版本变更未提交".into()).into());
        }
        Ok(OperationReceipt {
            operation_id,
            status: OperationStatus::Succeeded,
        })
    }
}
