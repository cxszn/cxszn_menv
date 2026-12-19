use super::*;
use crate::ini_backup::{check_ini_size, verify_artifact};
use cxszn_menv_domain::PhpIniProject;
use cxszn_menv_ports::PhpIniStore;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct IniSaveBinding {
    pub target_path: String,
    pub content_sha256: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub external: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legacy: Option<BackupSourceBinding>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<PhpIniProject>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<BackupSourceBinding>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct IniSaveOptions {
    pub external_confirmed: bool,
    pub legacy: Option<BackupSourceBinding>,
}

#[derive(Serialize)]
pub struct PhpIniLegacy {
    pub path: String,
    pub content: String,
    pub sha256: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PhpIniResult {
    pub runtime_id: String,
    pub path: Option<String>,
    pub content: String,
    pub truncated: bool,
    pub source_sha256: Option<String>,
    pub target_path: String,
    pub extension_dir: String,
    pub extensions: Vec<String>,
    pub legacy: Option<PhpIniLegacy>,
    pub project: Option<PhpIniProject>,
    pub template: Option<PhpIniLegacy>,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PhpIniSaveInfo {
    pub runtime_id: String,
    pub path: String,
    pub backup_path: Option<String>,
    pub operation_id: String,
}

fn check_text(bytes: &[u8]) -> Result<(), ApplicationError> {
    check_ini_size(bytes)?;
    if bytes.contains(&0) {
        return Err(PortError::InvalidPath("php.ini cannot contain NUL bytes".into()).into());
    }
    Ok(())
}

fn read_source(
    path: Option<PathBuf>,
    files: &dyn PhpIniStore,
) -> Result<(Option<BackupSourceBinding>, String), ApplicationError> {
    let Some(path) = path else {
        return Ok((None, String::new()));
    };
    let bytes = files.read_source(&path)?;
    check_text(&bytes)?;
    let content = String::from_utf8(bytes)
        .map_err(|_| PortError::InvalidPath("php.ini must be valid UTF-8 to edit".into()))?;
    let binding = BackupSourceBinding {
        path: path.to_string_lossy().into_owned(),
        sha256: hash_bytes(content.as_bytes()),
    };
    Ok((Some(binding), content))
}

fn read_legacy(
    executable: &Path,
    files: &dyn PhpIniStore,
) -> Result<(Option<BackupSourceBinding>, String), ApplicationError> {
    let path = if files.project().is_none() {
        files.legacy_path(executable)?
    } else {
        None
    };
    read_source(path, files)
}

fn read_template(
    executable: &Path,
    files: &dyn PhpIniStore,
) -> Result<Option<PhpIniLegacy>, ApplicationError> {
    let Some((path, content)) = files.template(executable)? else {
        return Ok(None);
    };
    check_text(content.as_bytes())?;
    Ok(Some(PhpIniLegacy {
        path: path.to_string_lossy().into_owned(),
        sha256: hash_bytes(content.as_bytes()),
        content,
    }))
}

struct IniContents {
    original: String,
    legacy: String,
}

fn save_runtime_id(request: &ChangeRequest) -> Result<&str, ApplicationError> {
    if request.action != ChangeAction::SaveIni
        || request.family != RuntimeFamily::Php
        || request.target_runtime_id.is_some()
    {
        return Err(ApplicationError::UnsupportedChangeAction);
    }
    request
        .runtime_id
        .as_ref()
        .map(RuntimeId::as_str)
        .ok_or(ApplicationError::MissingRuntimeId)
}

impl<S: EnvironmentStore, P: UserPathStore> Orchestrator<S, P> {
    fn ini_runtime<'a>(
        &self,
        snapshot: &'a EnvironmentSnapshot,
        runtime_id: &str,
    ) -> Result<&'a RuntimeRecord, ApplicationError> {
        let runtime = snapshot
            .runtimes
            .iter()
            .find(|item| item.id.as_str() == runtime_id)
            .ok_or(ApplicationError::RuntimeNotFound)?;
        if runtime.family != RuntimeFamily::Php {
            return Err(ApplicationError::RuntimeFamilyMismatch);
        }
        if self.is_app_owned_php_shim(runtime) {
            return Err(
                PortError::InvalidPath("cannot configure an app-owned PHP shim".into()).into(),
            );
        }
        Ok(runtime)
    }

    pub fn read_php_ini(
        &self,
        runtime_id: &str,
        files: &dyn PhpIniStore,
    ) -> Result<PhpIniResult, ApplicationError> {
        let snapshot = self.store.load()?;
        let runtime = self.ini_runtime(&snapshot, runtime_id)?;
        let executable = Path::new(&runtime.executable_path);
        let target = files.target_path(executable)?;
        let directory = executable
            .parent()
            .ok_or_else(|| PortError::InvalidPath("missing PHP directory".into()))?
            .join("ext");
        let (binding, content) = read_source(files.source_path(executable, None)?, files)?;
        let (legacy, old_content) = read_legacy(executable, files)?;
        let template = if binding.is_none() && legacy.is_none() {
            read_template(executable, files)?
        } else {
            None
        };
        Ok(PhpIniResult {
            runtime_id: runtime_id.to_owned(),
            path: binding.as_ref().map(|s| s.path.clone()),
            source_sha256: binding.map(|s| s.sha256),
            target_path: target.to_string_lossy().into_owned(),
            content,
            truncated: false,
            extension_dir: directory.to_string_lossy().into_owned(),
            extensions: files.extensions(&directory)?,
            project: files.project().cloned(),
            template,
            legacy: legacy.map(|old| PhpIniLegacy {
                path: old.path,
                sha256: old.sha256,
                content: old_content,
            }),
        })
    }

    pub fn plan_php_ini_save(
        &self,
        request: ChangeRequest,
        source: Option<BackupSourceBinding>,
        content: &str,
        files: &dyn PhpIniStore,
    ) -> Result<ChangePlan, ApplicationError> {
        self.plan_php_ini_save_with_options(
            request,
            source,
            content,
            files,
            IniSaveOptions::default(),
        )
    }

    pub fn plan_php_ini_save_with_options(
        &self,
        request: ChangeRequest,
        source: Option<BackupSourceBinding>,
        content: &str,
        files: &dyn PhpIniStore,
        options: IniSaveOptions,
    ) -> Result<ChangePlan, ApplicationError> {
        check_text(content.as_bytes())?;
        let snapshot = self.store.load()?;
        let runtime = self.ini_runtime(&snapshot, save_runtime_id(&request)?)?;
        let project = files.project();
        if project.is_some() && (options.external_confirmed || options.legacy.is_some()) {
            return Err(ApplicationError::PlanTampered);
        }
        let external = project.is_none() && runtime.ownership != Ownership::Managed;
        if external && !options.external_confirmed {
            return Err(ApplicationError::ConfirmationRequired);
        }
        let mut plan = self.plan_change(request)?;
        if plan.snapshot_hash != hash_snapshot(&snapshot)? {
            return Err(ApplicationError::StateChanged);
        }
        let executable = Path::new(&runtime.executable_path);
        let target = files.target_path(executable)?;
        let template = if source.is_none() && options.legacy.is_none() {
            if files.source_path(executable, None)?.is_some() {
                return Err(ApplicationError::StateChanged);
            }
            read_template(executable, files)?
                .filter(|t| t.content == content)
                .map(|t| BackupSourceBinding {
                    path: t.path,
                    sha256: t.sha256,
                })
        } else {
            None
        };
        if project.is_some() && source.is_none() && template.is_none() {
            return Err(ApplicationError::StateChanged);
        }
        plan.backup_source = source;
        plan.ini_save = Some(IniSaveBinding {
            target_path: target.to_string_lossy().into_owned(),
            content_sha256: hash_bytes(content.as_bytes()),
            external,
            legacy: options.legacy,
            project: project.cloned(),
            template,
        });
        self.checked_ini_source(&snapshot, &plan, files, false)?;
        plan.plan_hash = hash_plan(&plan)?;
        Ok(plan)
    }

    /// The host checks the source again under the operation lock before issuing approval.
    pub fn validate_php_ini_save_plan(
        &self,
        plan: &ChangePlan,
        files: &dyn PhpIniStore,
    ) -> Result<(), ApplicationError> {
        if plan.plan_hash != hash_plan(plan)? {
            return Err(ApplicationError::PlanTampered);
        }
        let snapshot = self.store.load()?;
        let replay = snapshot.operations.iter().any(|op| {
            op.plan_id == plan.plan_id
                && op.plan_hash.as_ref() == Some(&plan.plan_hash)
                && op.status == OperationStatus::Succeeded
        });
        if !replay && hash_snapshot(&snapshot)? != plan.snapshot_hash {
            return Err(ApplicationError::StateChanged);
        }
        self.checked_ini_source(&snapshot, plan, files, replay)?;
        Ok(())
    }

    fn checked_ini_source<'a, 'p>(
        &self,
        snapshot: &'a EnvironmentSnapshot,
        plan: &'p ChangePlan,
        files: &dyn PhpIniStore,
        replay: bool,
    ) -> Result<(&'a Path, &'p IniSaveBinding, IniContents), ApplicationError> {
        let runtime = self.ini_runtime(snapshot, save_runtime_id(&plan.request)?)?;
        let executable = Path::new(&runtime.executable_path);
        let save = plan
            .ini_save
            .as_ref()
            .ok_or(ApplicationError::PlanTampered)?;
        if !plan.requires_confirmation
            || plan.php_commands.is_some()
            || plan.php_files.is_some()
            || plan.php_upgrade.is_some()
            || plan.php_site.is_some()
            || save.project.as_ref() != files.project()
            || save.external != (save.project.is_none() && runtime.ownership != Ownership::Managed)
            || (save.project.is_some()
                && (save.legacy.is_some()
                    || (plan.backup_source.is_none() && save.template.is_none())))
            || (save.template.is_some() && (plan.backup_source.is_some() || save.legacy.is_some()))
            || save.content_sha256.len() != 64
            || !save.content_sha256.bytes().all(|b| b.is_ascii_hexdigit())
            || files.target_path(executable)? != Path::new(&save.target_path)
        {
            return Err(ApplicationError::PlanTampered);
        }
        let (source, original) = read_source(files.source_path(executable, None)?, files)?;
        let (legacy, old_content) = read_legacy(executable, files)?;
        let expected = if replay {
            Some(BackupSourceBinding {
                path: save.target_path.clone(),
                sha256: save.content_sha256.clone(),
            })
        } else {
            plan.backup_source.clone()
        };
        let expected_legacy = if replay { None } else { save.legacy.as_ref() };
        if source != expected || legacy.as_ref() != expected_legacy {
            return Err(ApplicationError::StateChanged);
        }
        if let Some(template) = save.template.as_ref().filter(|_| !replay) {
            if template.sha256 != save.content_sha256 {
                return Err(ApplicationError::PlanTampered);
            }
            if !read_template(executable, files)?
                .is_some_and(|t| t.path == template.path && t.sha256 == template.sha256)
            {
                return Err(ApplicationError::StateChanged);
            }
        }
        // Resolve the two originals before accepting an edited draft.
        if legacy
            .as_ref()
            .is_some_and(|old| old.sha256 != save.content_sha256)
            && !source
                .as_ref()
                .is_some_and(|local| local.sha256 == save.content_sha256)
        {
            return Err(ApplicationError::PlanTampered);
        }
        Ok((
            executable,
            save,
            IniContents {
                original,
                legacy: old_content,
            },
        ))
    }

    /// The caller holds the native operation lock across verification, publication and audit.
    pub fn apply_php_ini_save(
        &self,
        plan: &ChangePlan,
        token: Option<&ConfirmationToken>,
        content: &str,
        files: &dyn PhpIniStore,
    ) -> Result<PhpIniSaveInfo, ApplicationError> {
        check_text(content.as_bytes())?;
        Uuid::parse_str(&plan.plan_id).map_err(|_| ApplicationError::PlanTampered)?;
        let (mut snapshot, previous) = self.prepare_change(plan, token)?;
        let (executable, save, contents) =
            self.checked_ini_source(&snapshot, plan, files, previous.is_some())?;
        if save.content_sha256 != hash_bytes(content.as_bytes()) {
            return Err(ApplicationError::PlanTampered);
        }
        let operation_id = match &previous {
            Some(receipt) if receipt.status == OperationStatus::Succeeded => {
                receipt.operation_id.clone()
            }
            Some(_) => return Err(ApplicationError::IdempotencyConflict),
            None => Uuid::new_v4().to_string(),
        };
        let keep_local = save.legacy.is_some()
            && plan
                .backup_source
                .as_ref()
                .is_some_and(|local| local.sha256 == save.content_sha256);
        let backup_path = if let Some(source) = plan.backup_source.as_ref().filter(|_| !keep_local)
        {
            let artifact = if previous.is_some() {
                files.get_backup(&plan.plan_id)?
            } else {
                files.create_backup(&plan.plan_id, contents.original.as_bytes())?
            };
            let path = artifact.path.to_string_lossy().into_owned();
            if verify_artifact(&artifact, source).is_err() {
                return Err(PortError::BackupRecoveryRequired { backup_path: path }.into());
            }
            Some(path)
        } else {
            None
        };
        if previous.is_none() && !keep_local {
            let expected = plan
                .backup_source
                .as_ref()
                .filter(|s| s.path == save.target_path)
                .map(|_| contents.original.as_bytes());
            files
                .publish(executable, &plan.plan_id, expected, content.as_bytes())
                .map_err(|error| match (&backup_path, error) {
                    (_, error @ PortError::IniRecoveryRequired { .. }) | (None, error) => error,
                    (Some(path), _) => PortError::BackupRecoveryRequired {
                        backup_path: path.clone(),
                    },
                })?;
        }
        if previous.is_none() {
            if let Some(old) = &save.legacy {
                files
                    .retire_legacy(executable, &plan.plan_id, contents.legacy.as_bytes())
                    .map_err(|error| match error {
                        PortError::IniRecoveryRequired { .. } => error,
                        _ => PortError::IniRecoveryRequired {
                            path: old.path.clone(),
                        },
                    })?;
            }
            if save.project.is_none() {
                let id = save_runtime_id(&plan.request)?;
                let runtime = snapshot
                    .runtimes
                    .iter_mut()
                    .find(|r| r.id.as_str() == id)
                    .ok_or(ApplicationError::RuntimeNotFound)?;
                runtime.ini = cxszn_menv_domain::RuntimeIniInfo {
                    source: cxszn_menv_domain::RuntimeIniSource::Explicit,
                    path: Some(save.target_path.clone()),
                };
            }
            update_snapshot_after_change(
                &mut snapshot,
                &plan.request,
                operation_id.clone(),
                EnvironmentChangeAction::SaveIni,
                plan.plan_id.clone(),
                unix_epoch_iso(now_epoch_seconds()),
                plan.plan_hash.clone(),
            )?;
            self.store
                .save(&snapshot)
                .map_err(|_| PortError::IniRecoveryRequired {
                    path: save.target_path.clone(),
                })?;
        }
        Ok(PhpIniSaveInfo {
            runtime_id: save_runtime_id(&plan.request)?.to_owned(),
            path: save.target_path.clone(),
            backup_path,
            operation_id,
        })
    }
}
