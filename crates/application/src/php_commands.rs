use super::*;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PhpCommandChange {
    pub command: String,
    pub replaced_runtime_id: Option<RuntimeId>,
    pub previous_default_id: Option<RuntimeId>,
    pub default_id: Option<RuntimeId>,
    pub bindings: BTreeMap<String, RuntimeId>,
    pub path_hash: String,
}

impl ChangeAction {
    pub(super) fn is_php_command(&self) -> bool {
        matches!(
            self,
            Self::Enable | Self::Disable | Self::Switch | Self::SetDefault
        )
    }
}

fn command_names(runtime: &RuntimeRecord) -> Result<(String, Option<String>), ApplicationError> {
    let mut parts = runtime.version.as_deref().unwrap_or_default().split('.');
    let mut number = || parts.next().and_then(|part| part.parse::<u32>().ok());
    match (number(), number(), number(), parts.next()) {
        (Some(major @ 5..=8), Some(minor @ 0..=9), Some(patch), None) => Ok((
            format!("php{major}{minor}"),
            // The bundled Composer 2.11.4 requires PHP 7.2.5 or newer.
            ((major, minor, patch) >= (7, 2, 5)).then(|| format!("composer{major}{minor}")),
        )),
        _ => Err(ApplicationError::UnsupportedChangeAction),
    }
}

impl PhpCommandChange {
    pub(super) fn preview(
        snapshot: &EnvironmentSnapshot,
        request: &ChangeRequest,
        path: &[String],
    ) -> Result<Self, ApplicationError> {
        if request.family != RuntimeFamily::Php
            || (request.action == ChangeAction::Switch) != request.target_runtime_id.is_some()
        {
            return Err(ApplicationError::UnsupportedChangeAction);
        }
        let id = request
            .target_runtime_id
            .as_ref()
            .or(request.runtime_id.as_ref())
            .ok_or(ApplicationError::MissingRuntimeId)?;
        let target = snapshot
            .runtimes
            .iter()
            .find(|r| r.id == *id && r.family == RuntimeFamily::Php)
            .ok_or(ApplicationError::RuntimeNotFound)?;
        if request.action == ChangeAction::SetDefault && target.activation != Activation::Active {
            return Err(ApplicationError::InvalidActivationTransition);
        }
        if request.action != ChangeAction::Disable
            && matches!(
                target.availability,
                Availability::Unsupported | Availability::InvalidPath | Availability::NotInstalled
            )
        {
            return Err(ApplicationError::UnsupportedChangeAction);
        }
        let (command, composer) = command_names(target)?;
        let previous_default_id = snapshot.path_lease.runtime_id.clone();
        if request.action == ChangeAction::Disable {
            let mut bindings = published_bindings(snapshot);
            bindings.retain(|_, bound| bound != id);
            return Ok(Self {
                command,
                replaced_runtime_id: None,
                previous_default_id,
                default_id: bindings.get("php").cloned(),
                bindings,
                path_hash: hash_path_entries(path),
            });
        }
        let mut default_id = previous_default_id.clone();
        let mut bindings = BTreeMap::new();
        let mut replaced_runtime_id = None;
        let mut had_active = false;
        for runtime in snapshot
            .runtimes
            .iter()
            .filter(|r| r.family == RuntimeFamily::Php && r.activation == Activation::Active)
        {
            had_active = true;
            if runtime.id == *id {
                continue;
            }
            let (name, composer) = command_names(runtime)?;
            if name == command {
                replaced_runtime_id = Some(runtime.id.clone());
                if previous_default_id.as_ref() == Some(&runtime.id) {
                    default_id = Some(id.clone());
                }
                continue;
            }
            if bindings.insert(name, runtime.id.clone()).is_some() {
                return Err(ApplicationError::InvalidActivationTransition);
            }
            bindings.extend(composer.map(|name| (name, runtime.id.clone())));
        }
        bindings.insert(command.clone(), id.clone());
        bindings.extend(composer.map(|name| (name, id.clone())));
        if !had_active
            || matches!(
                request.action,
                ChangeAction::Switch | ChangeAction::SetDefault
            )
        {
            default_id = Some(id.clone());
        }
        if let Some(default) = &default_id {
            if !bindings.values().any(|value| value == default) {
                return Err(ApplicationError::StateChanged);
            }
            if bindings
                .iter()
                .any(|(name, id)| name.starts_with("composer") && id == default)
            {
                bindings.insert("composer".into(), default.clone());
            }
            bindings.insert("php".into(), default.clone());
        }
        Ok(Self {
            command,
            replaced_runtime_id,
            previous_default_id,
            default_id,
            bindings,
            path_hash: hash_path_entries(path),
        })
    }
}

fn published_bindings(snapshot: &EnvironmentSnapshot) -> BTreeMap<String, RuntimeId> {
    let lease = &snapshot.path_lease;
    let mut commands = lease.php_commands.clone();
    // Older installations published only php.exe, even when several records were active.
    if commands.is_empty() && lease.enabled {
        if let Some(id) = &lease.runtime_id {
            commands.insert("php".to_owned(), id.clone());
        }
    }
    commands
}

pub(super) fn targets(
    snapshot: &EnvironmentSnapshot,
) -> Result<BTreeMap<String, PathBuf>, ApplicationError> {
    published_bindings(snapshot)
        .into_iter()
        .map(|(name, id)| {
            let runtime = snapshot
                .runtimes
                .iter()
                .find(|r| r.id == id && r.family == RuntimeFamily::Php)
                .ok_or(ApplicationError::RuntimeNotFound)?;
            Ok((name, PathBuf::from(&runtime.executable_path)))
        })
        .collect()
}

impl<S: EnvironmentStore, P: UserPathStore> Orchestrator<S, P> {
    pub(super) fn apply_php_commands(
        &self,
        mut snapshot: EnvironmentSnapshot,
        plan: &ChangePlan,
    ) -> Result<OperationReceipt, ApplicationError> {
        let change = PhpCommandChange::preview(&snapshot, &plan.request, &self.path_store.read()?)?;
        if plan.php_commands.as_ref() != Some(&change) {
            return Err(ApplicationError::StateChanged);
        }
        let before = targets(&snapshot)?;
        let timestamp = unix_epoch_iso(now_epoch_seconds());
        self.set_php_bindings(&mut snapshot, &change, &timestamp);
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
        self.commit_php_bindings(&before, &mut snapshot, None)?;
        Ok(OperationReceipt {
            operation_id,
            status: OperationStatus::Succeeded,
        })
    }

    pub(super) fn set_php_bindings(
        &self,
        snapshot: &mut EnvironmentSnapshot,
        change: &PhpCommandChange,
        timestamp: &str,
    ) {
        let lease = &mut snapshot.path_lease;
        lease.php_commands = change.bindings.clone();
        lease.runtime_id = change.default_id.clone();
        lease.enabled = !lease.php_commands.is_empty();
        lease.path = lease
            .enabled
            .then(|| self.shim_directory.to_string_lossy().into_owned());
        lease.updated_at = Some(timestamp.to_owned());
    }

    pub(super) fn commit_php_bindings(
        &self,
        before: &BTreeMap<String, PathBuf>,
        snapshot: &mut EnvironmentSnapshot,
        migration_plan: Option<&str>,
    ) -> Result<(), PortError> {
        let after = targets(snapshot)
            .map_err(|_| PortError::Platform("PHP 命令指向的运行时不存在".into()))?;
        self.path_store.sync_php_commands(
            &self.shim_directory,
            before,
            &after,
            migration_plan,
            &mut |entries| {
                snapshot.path_lease.hash = hash_path_entries(&entries);
                snapshot.path_lease.entries = entries;
                self.store.save(snapshot)
            },
        )
    }
}
