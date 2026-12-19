use super::*;
use cxszn_menv_domain::ManualPhpRemoval;
use cxszn_menv_ports::PhpFileStore;

fn source_id(request: &ChangeRequest) -> Result<&RuntimeId, ApplicationError> {
    if !matches!(
        request.action,
        ChangeAction::Migrate | ChangeAction::Uninstall
    ) || request.family != RuntimeFamily::Php
        || request.target_runtime_id.is_some()
    {
        return Err(ApplicationError::UnsupportedChangeAction);
    }
    request
        .runtime_id
        .as_ref()
        .ok_or(ApplicationError::MissingRuntimeId)
}

// Follow a migration back to its installation without assigning another install's backups.
pub(super) fn installation_history(
    snapshot: &EnvironmentSnapshot,
    id: &RuntimeId,
) -> (bool, Vec<String>) {
    let mut current = id.clone();
    let mut backups = Vec::new();
    let mut owned = false;
    for op in snapshot.operations.iter().rev() {
        if op.runtime_id != current || op.status != OperationStatus::Succeeded {
            continue;
        }
        match op.action {
            EnvironmentChangeAction::BackupIni | EnvironmentChangeAction::SaveIni => {
                backups.push(op.plan_id.clone());
            }
            EnvironmentChangeAction::Migrate => {
                owned = true;
                if let Some(previous) = &op.previous_runtime_id {
                    current = previous.clone();
                }
            }
            EnvironmentChangeAction::Install => {
                owned = true;
                break;
            }
            EnvironmentChangeAction::Upgrade | EnvironmentChangeAction::Rollback => owned = true,
            EnvironmentChangeAction::Uninstall => break,
            _ => {}
        }
    }
    (owned, backups)
}

fn relocated(
    runtime: &RuntimeRecord,
    change: &PhpFileChange,
) -> Result<Option<RuntimeRecord>, ApplicationError> {
    let Some(destination) = change.destination_directory.as_deref() else {
        return Ok(None);
    };
    let mut moved = runtime.clone();
    moved.executable_path = format!(r"{destination}\php.exe");
    moved.root_path = destination.into();
    moved.id = RuntimeId::windows_php(&moved.executable_path)
        .map_err(|_| PortError::InvalidPath("迁移目标路径过长".into()))?;
    if let Some(path) = &runtime.ini.path {
        let path = path.replace('/', "\\");
        let old = format!("{}\\", change.install_directory);
        if path
            .get(..old.len())
            .is_some_and(|s| s.eq_ignore_ascii_case(&old))
        {
            moved.ini.path = Some(format!("{}\\{}", destination, &path[old.len()..]));
        } else if change
            .ini_path
            .as_ref()
            .is_some_and(|ini| ini.eq_ignore_ascii_case(&path))
        {
            // The launcher resolves the new private configuration from the new executable.
            moved.ini.path = None;
            moved.ini.source = cxszn_menv_domain::RuntimeIniSource::Unknown;
        }
    }
    Ok(Some(moved))
}

impl<S: EnvironmentStore, P: UserPathStore> Orchestrator<S, P> {
    pub fn plan_php_files(
        &self,
        request: ChangeRequest,
        files: &dyn PhpFileStore,
    ) -> Result<ChangePlan, ApplicationError> {
        self.plan_file_change(request, None, files)
    }

    pub fn plan_manual_php_removal(
        &self,
        request: ChangeRequest,
        removal: ManualPhpRemoval,
        files: &dyn PhpFileStore,
    ) -> Result<ChangePlan, ApplicationError> {
        self.plan_file_change(request, Some(removal), files)
    }

    fn plan_file_change(
        &self,
        request: ChangeRequest,
        removal: Option<ManualPhpRemoval>,
        files: &dyn PhpFileStore,
    ) -> Result<ChangePlan, ApplicationError> {
        if request.idempotency_key.trim().is_empty() {
            return Err(ApplicationError::MissingIdempotencyKey);
        }
        if request.actor.trim().is_empty() {
            return Err(ApplicationError::MissingActor);
        }
        let snapshot = self.store.load()?;
        let (effect, commands) = self.inspect_php_files(&snapshot, &request, removal, files)?;
        Self::build_plan(&snapshot, request, commands, Some(effect))
    }

    fn inspect_php_files(
        &self,
        snapshot: &EnvironmentSnapshot,
        request: &ChangeRequest,
        removal: Option<ManualPhpRemoval>,
        files: &dyn PhpFileStore,
    ) -> Result<(PhpFileChange, Option<PhpCommandChange>), ApplicationError> {
        let id = source_id(request)?;
        let runtime = snapshot
            .runtimes
            .iter()
            .find(|r| &r.id == id)
            .ok_or(ApplicationError::RuntimeNotFound)?;
        let eligible = match removal {
            Some(_) => {
                request.action == ChangeAction::Uninstall
                    && runtime.ownership == Ownership::Manual
                    && runtime.availability == Availability::Manual
            }
            None => {
                runtime.ownership == Ownership::Managed
                    && runtime.availability == Availability::Managed
            }
        };
        if !eligible || runtime.family != RuntimeFamily::Php || self.is_app_owned_php_shim(runtime)
        {
            return Err(ApplicationError::UnsupportedChangeAction);
        }
        if snapshot
            .operations
            .iter()
            .any(|op| &op.runtime_id == id && op.php_cleanup.is_some())
        {
            return Err(ApplicationError::OperationBusy);
        }
        let (owned, backups) = installation_history(snapshot, id);
        let migrate = request.action == ChangeAction::Migrate;
        let version = match runtime.version.as_deref() {
            Some(version) => version,
            None if removal == Some(ManualPhpRemoval::Unregister) => "",
            None => return Err(ApplicationError::UnsupportedChangeAction),
        };
        let executable = Path::new(&runtime.executable_path);
        let change = match removal {
            Some(mode) => {
                if RuntimeId::windows_php(&runtime.executable_path)
                    .as_ref()
                    .ok()
                    != Some(id)
                {
                    return Err(ApplicationError::StateChanged);
                }
                files.inspect_manual(executable, version, mode, &backups)?
            }
            None => files.inspect(executable, version, migrate, &backups)?,
        };
        if removal.is_none() && !owned && change.journal_path.is_none() {
            return Err(
                PortError::InvalidPath("缺少该版本的安装记录，无法确认目录归属".into()).into(),
            );
        }
        let moved = relocated(runtime, &change)?;
        if migrate != moved.is_some()
            || change.manual_removal != removal
            || (removal.is_some() && change.journal_path.is_some())
            || (removal == Some(ManualPhpRemoval::Unregister)
                && change.processes.as_ref().is_some_and(|p| !p.is_empty()))
            || change.source_identity.is_empty()
            || change.processes.is_some() == migrate
        {
            return Err(ApplicationError::PlanTampered);
        }
        for root in std::iter::once(&change.install_directory).chain(&change.destination_directory)
        {
            let prefix = format!("{}\\", normalize_runtime_path(root));
            if removal != Some(ManualPhpRemoval::Unregister)
                && snapshot.runtimes.iter().any(|r| {
                    r.id != *id && normalize_runtime_path(&r.executable_path).starts_with(&prefix)
                })
            {
                return Err(PortError::InvalidPath(
                    "目录内还有其他已登记的运行时，未执行操作".into(),
                )
                .into());
            }
        }
        let lease = &snapshot.path_lease;
        let has_command = lease.runtime_id.as_ref() == Some(id)
            || lease.php_commands.values().any(|bound| bound == id);
        if runtime.activation == Activation::Disabled && !has_command {
            return Ok((change, None));
        }
        if runtime.activation != Activation::Active {
            return Err(ApplicationError::InvalidActivationTransition);
        }
        let mut command_request = request.clone();
        command_request.action = if migrate {
            ChangeAction::Enable
        } else {
            ChangeAction::Disable
        };
        let mut commands =
            PhpCommandChange::preview(snapshot, &command_request, &self.path_store.read()?)?;
        if let Some(moved) = moved {
            if commands.replaced_runtime_id.is_some() {
                return Err(ApplicationError::InvalidActivationTransition);
            }
            for bound in commands.bindings.values_mut() {
                if bound == id {
                    *bound = moved.id.clone();
                }
            }
            commands.default_id = commands.bindings.get("php").cloned();
        }
        Ok((change, Some(commands)))
    }

    fn check_php_files(
        &self,
        snapshot: &EnvironmentSnapshot,
        plan: &ChangePlan,
        files: &dyn PhpFileStore,
    ) -> Result<(), ApplicationError> {
        if plan.plan_hash != hash_plan(plan)?
            || !plan.requires_confirmation
            || plan.ini_save.is_some()
            || plan.backup_source.is_some()
            || plan.php_upgrade.is_some()
        {
            return Err(ApplicationError::PlanTampered);
        }
        if hash_snapshot(snapshot)? != plan.snapshot_hash {
            return Err(ApplicationError::StateChanged);
        }
        let approved = plan
            .php_files
            .as_ref()
            .ok_or(ApplicationError::PlanTampered)?;
        let (mut effect, commands) =
            self.inspect_php_files(snapshot, &plan.request, approved.manual_removal, files)?;
        if let Some(running) = &effect.processes {
            let allowed = approved
                .processes
                .as_ref()
                .ok_or(ApplicationError::PlanTampered)?;
            // A process can exit on its own. A new instance always requires fresh approval.
            if running.iter().any(|process| !allowed.contains(process)) {
                return Err(PortError::PhpProcessesChanged.into());
            }
            effect.processes.clone_from(&approved.processes);
        }
        if &effect != approved || plan.php_commands != commands {
            return Err(ApplicationError::StateChanged);
        }
        Ok(())
    }

    pub fn validate_php_file_approval(
        &self,
        plan: &ChangePlan,
        files: &dyn PhpFileStore,
    ) -> Result<(), ApplicationError> {
        self.check_php_files(&self.store.load()?, plan, files)
    }

    pub fn apply_php_files(
        &self,
        plan: &ChangePlan,
        token: Option<&ConfirmationToken>,
        files: &dyn PhpFileStore,
    ) -> Result<OperationReceipt, ApplicationError> {
        let id = source_id(&plan.request)?;
        let (mut snapshot, replay) = self.prepare_change(plan, token)?;
        if let Some(receipt) = replay {
            return self.retry_php_cleanup(&receipt.operation_id, files);
        }
        self.check_php_files(&snapshot, plan, files)?;
        let change = plan
            .php_files
            .as_ref()
            .ok_or(ApplicationError::PlanTampered)?;
        let index = snapshot
            .runtimes
            .iter()
            .position(|r| &r.id == id)
            .ok_or(ApplicationError::RuntimeNotFound)?;
        let before = plan
            .php_commands
            .as_ref()
            .map(|_| php_commands::targets(&snapshot))
            .transpose()?;
        let timestamp = unix_epoch_iso(now_epoch_seconds());
        if let Some(commands) = &plan.php_commands {
            self.set_php_bindings(&mut snapshot, commands, &timestamp);
        }
        let operation_id = Uuid::new_v4().to_string();
        update_snapshot_after_change(
            &mut snapshot,
            &plan.request,
            operation_id.clone(),
            operation_action(&plan.request.action)?,
            plan.plan_id.clone(),
            timestamp,
            plan.plan_hash.clone(),
        )?;
        let op = snapshot
            .operations
            .last_mut()
            .expect("operation was just appended");
        op.status = OperationStatus::Running;
        let mut cleanup = change.clone();
        cleanup.processes = None;
        op.php_cleanup = Some(cleanup);
        let moved = relocated(&snapshot.runtimes[index], change)?;
        for site in snapshot
            .php_sites
            .iter_mut()
            .filter(|s| &s.runtime_id == id && !s.binding_removed)
        {
            if let Some(runtime) = &moved {
                site.runtime_id.clone_from(&runtime.id);
                site.executable_path.clone_from(&runtime.executable_path);
            } else {
                site.binding_removed = true;
            }
            site.updated_at.clone_from(&snapshot.updated_at);
        }
        if let Some(moved) = moved {
            op.previous_runtime_id = Some(id.clone());
            op.runtime_id = moved.id.clone();
            snapshot.runtimes[index] = moved;
        } else {
            snapshot.runtimes.remove(index);
        }
        files.apply(change, &plan.plan_id, &mut || {
            if let Some(before) = &before {
                self.commit_php_bindings(
                    before,
                    &mut snapshot,
                    change
                        .destination_directory
                        .as_ref()
                        .map(|_| plan.plan_id.as_str()),
                )
            } else {
                self.store.save(&snapshot)
            }
        })?;
        self.complete_php_cleanup(snapshot, &operation_id, files)
    }

    pub fn retry_php_cleanup(
        &self,
        operation_id: &str,
        files: &dyn PhpFileStore,
    ) -> Result<OperationReceipt, ApplicationError> {
        self.complete_php_cleanup(self.store.load()?, operation_id, files)
    }

    fn complete_php_cleanup(
        &self,
        mut snapshot: EnvironmentSnapshot,
        operation_id: &str,
        files: &dyn PhpFileStore,
    ) -> Result<OperationReceipt, ApplicationError> {
        let op = snapshot
            .operations
            .iter_mut()
            .find(|op| op.operation_id == operation_id)
            .ok_or(ApplicationError::OperationNotFound)?;
        if !matches!(
            op.action,
            EnvironmentChangeAction::Uninstall | EnvironmentChangeAction::Migrate
        ) || op.plan_hash.is_none()
        {
            return Err(ApplicationError::UnsupportedChangeAction);
        }
        let error = |source: PortError| ApplicationError::PhpCleanupRequired {
            operation_id: operation_id.to_owned(),
            reason: source.to_string(),
        };
        if let Some(pending) = &op.php_cleanup {
            if pending.manual_removal.is_some() {
                let executable = format!(
                    r"{}\php.exe",
                    pending.install_directory.trim_end_matches(['\\', '/'])
                );
                if op.action != EnvironmentChangeAction::Uninstall
                    || RuntimeId::windows_php(&executable).as_ref().ok() != Some(&op.runtime_id)
                {
                    return Err(ApplicationError::PlanTampered);
                }
            }
            files.finish(pending, &op.plan_id).map_err(error)?;
            op.php_cleanup = None;
            op.status = OperationStatus::Succeeded;
            op.updated_at = unix_epoch_iso(now_epoch_seconds());
            snapshot.updated_at = op.updated_at.clone();
            self.store.save(&snapshot).map_err(error)?;
        } else if op.status != OperationStatus::Succeeded {
            return Err(ApplicationError::InvalidActivationTransition);
        }
        Ok(OperationReceipt {
            operation_id: operation_id.to_owned(),
            status: OperationStatus::Succeeded,
        })
    }
}
