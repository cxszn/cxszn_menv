use super::*;
use cxszn_menv_domain::{is_blocked_web_port, Health, PhpSite, PhpSiteChange, PhpSiteProject};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PhpSiteDraft {
    pub id: Option<String>,
    pub runtime_id: RuntimeId,
    pub name: String,
    pub docroot: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<PhpSiteProject>,
    pub port: u16,
    #[serde(default)]
    pub allow_duplicate: bool,
}

fn valid_site_component(part: &str) -> bool {
    !part.is_empty()
        && !part.ends_with([' ', '.'])
        && !part.contains(['\\', ':', '"', '<', '>', '|', '*', '?'])
        && !part.chars().any(char::is_control)
}

fn local_site_path(path: &str) -> bool {
    matches!(path.as_bytes(), [drive, b':', b'/' | b'\\', ..] if drive.is_ascii_alphabetic())
        && path[3..].split(['\\', '/']).all(valid_site_component)
}

fn check_project(project: &PhpSiteProject, docroot: &str) -> Result<(), PortError> {
    let run = &project.run_directory;
    if !local_site_path(&project.project_root)
        || (run != "." && !run.split('/').all(valid_site_component))
    {
        return Err(PortError::InvalidPath(
            "请选择本机项目根目录，运行目录应为 . 或项目内的相对子目录。".into(),
        ));
    }
    let mut expected = normalize_runtime_path(&project.project_root);
    if run != "." {
        expected.push('\\');
        expected.push_str(&normalize_runtime_path(run));
    }
    if normalize_runtime_path(docroot) != expected {
        return Err(PortError::InvalidPath(
            "网站目录与项目运行目录不一致。".into(),
        ));
    }
    if !matches!(
        project.framework.as_str(),
        "laravel"
            | "thinkphp"
            | "symfony"
            | "yii2"
            | "codeigniter"
            | "wordpress"
            | "php"
            | "custom"
    ) || !matches!(project.server_mode.as_str(), "auto" | "php" | "laravel")
    {
        return Err(PortError::InvalidPath(
            "请选择支持的框架和启动方式。".into(),
        ));
    }
    match (project.ini_mode.as_str(), project.ini_path.as_deref()) {
        ("version" | "minimal", None) => Ok(()),
        ("custom", Some(path))
            if local_site_path(path) && path.to_ascii_lowercase().ends_with(".ini") =>
        {
            Ok(())
        }
        _ => Err(PortError::InvalidPath(
            "请检查 PHP 配置来源，自定义配置须选择本机 .ini 文件。".into(),
        )),
    }
}

impl ChangeAction {
    pub(super) fn is_php_site(&self) -> bool {
        matches!(self, Self::SaveSite | Self::RemoveSite)
    }
}

impl<S: EnvironmentStore, P: UserPathStore> Orchestrator<S, P> {
    pub fn plan_php_site(
        &self,
        request: ChangeRequest,
        draft: Option<PhpSiteDraft>,
        site_id: Option<&str>,
        server_id: Option<&str>,
    ) -> Result<ChangePlan, ApplicationError> {
        if request.idempotency_key.trim().is_empty() {
            return Err(ApplicationError::MissingIdempotencyKey);
        }
        if request.actor.trim().is_empty() {
            return Err(ApplicationError::MissingActor);
        }
        let snapshot = self.store.load()?;
        let mut plan = Self::build_plan(&snapshot, request, None, None)?;
        let existing = site_id
            .map(|id| {
                snapshot
                    .php_sites
                    .iter()
                    .find(|s| s.id == id)
                    .ok_or(ApplicationError::StateChanged)
            })
            .transpose()?;
        let allow_duplicate = draft.as_ref().is_some_and(|d| d.allow_duplicate);
        let site = match (&plan.request.action, draft) {
            (ChangeAction::SaveSite, Some(draft)) if draft.id.as_deref() == site_id => {
                if draft.name.chars().any(char::is_control) {
                    return Err(PortError::InvalidPath("网站名称不能包含控制字符。".into()).into());
                }
                let runtime = self.site_runtime(&snapshot, &draft.runtime_id)?;
                let now = unix_epoch_iso(plan.created_at_epoch_seconds);
                PhpSite {
                    id: draft.id.unwrap_or_else(|| plan.plan_id.clone()),
                    runtime_id: runtime.id.clone(),
                    executable_path: runtime.executable_path.clone(),
                    version: runtime
                        .version
                        .clone()
                        .ok_or(ApplicationError::RuntimeNotFound)?,
                    name: draft.name.trim().into(),
                    docroot: draft.docroot,
                    project: draft.project,
                    port: draft.port,
                    created_at: existing.map_or_else(|| now.clone(), |s| s.created_at.clone()),
                    updated_at: now,
                    binding_removed: false,
                }
            }
            (ChangeAction::RemoveSite, None) => {
                existing.ok_or(ApplicationError::StateChanged)?.clone()
            }
            _ => return Err(ApplicationError::UnsupportedChangeAction),
        };
        plan.php_site = Some(PhpSiteChange {
            site,
            server_id: server_id.map(str::to_owned),
            allow_duplicate,
        });
        self.check_php_site(&snapshot, &plan)?;
        plan.plan_hash = hash_plan(&plan)?;
        Ok(plan)
    }

    fn site_runtime<'a>(
        &self,
        snapshot: &'a EnvironmentSnapshot,
        id: &RuntimeId,
    ) -> Result<&'a RuntimeRecord, ApplicationError> {
        let runtime = snapshot
            .runtimes
            .iter()
            .find(|r| &r.id == id)
            .ok_or(ApplicationError::RuntimeNotFound)?;
        if runtime.family != RuntimeFamily::Php {
            return Err(ApplicationError::RuntimeFamilyMismatch);
        }
        if matches!(
            runtime.availability,
            Availability::NotInstalled | Availability::Unsupported | Availability::InvalidPath
        ) || runtime.health == Health::Error
            || self.is_app_owned_php_shim(runtime)
            || runtime.executable_path.trim().is_empty()
            || runtime
                .version
                .as_deref()
                .is_none_or(|v| v.trim().is_empty())
        {
            return Err(
                PortError::InvalidPath("所选 PHP 不可用，请重新扫描并检查版本。".into()).into(),
            );
        }
        Ok(runtime)
    }

    pub(super) fn check_php_site(
        &self,
        snapshot: &EnvironmentSnapshot,
        plan: &ChangePlan,
    ) -> Result<(), ApplicationError> {
        let change = plan
            .php_site
            .as_ref()
            .ok_or(ApplicationError::PlanTampered)?;
        let site = &change.site;
        if !plan.requires_confirmation
            || plan.request.family != RuntimeFamily::Php
            || plan.request.runtime_id.as_ref() != Some(&site.runtime_id)
            || plan.request.target_runtime_id.is_some()
            || plan.backup_source.is_some()
            || plan.ini_save.is_some()
            || plan.php_commands.is_some()
            || plan.php_files.is_some()
            || plan.php_upgrade.is_some()
        {
            return Err(ApplicationError::PlanTampered);
        }
        let existing = snapshot.php_sites.iter().find(|s| s.id == site.id);
        if plan.request.action == ChangeAction::RemoveSite {
            // Removing a saved definition remains possible after its PHP installation is gone.
            if existing != Some(site) || change.allow_duplicate {
                return Err(ApplicationError::PlanTampered);
            }
            return Ok(());
        }
        if plan.request.action != ChangeAction::SaveSite {
            return Err(ApplicationError::UnsupportedChangeAction);
        }
        let runtime = self.site_runtime(snapshot, &site.runtime_id)?;
        let now = unix_epoch_iso(plan.created_at_epoch_seconds);
        if site.binding_removed
            || site.executable_path != runtime.executable_path
            || runtime.version.as_ref() != Some(&site.version)
            || site.updated_at != now
            || site.created_at != existing.map_or(&now, |s| &s.created_at).as_str()
            || (existing.is_none() && (site.id != plan.plan_id || change.server_id.is_some()))
        {
            return Err(ApplicationError::PlanTampered);
        }
        if site.name.is_empty()
            || site.name != site.name.trim()
            || site.name.chars().any(char::is_control)
            || site.name.chars().count() > 80
        {
            return Err(PortError::InvalidPath(
                "请输入 1 至 80 个字符的网站名称，不能包含控制字符。".into(),
            )
            .into());
        }
        if site.port < 1024 {
            return Err(PortError::InvalidPath("网站端口应为 1024 至 65535。".into()).into());
        }
        if is_blocked_web_port(site.port) {
            return Err(PortError::InvalidPath("浏览器限制访问此端口，请更换端口。".into()).into());
        }
        if site.docroot.trim().is_empty() {
            return Err(PortError::InvalidPath("请选择网站根目录。".into()).into());
        }
        if let Some(project) = &site.project {
            check_project(project, &site.docroot)?;
        }
        let mut others = snapshot.php_sites.iter().filter(|s| s.id != site.id);
        if others.clone().any(|s| s.port == site.port) {
            return Err(PortError::PhpServerPortInUse(site.port).into());
        }
        let root = normalize_runtime_path(&site.docroot);
        let executable = normalize_runtime_path(&site.executable_path);
        let same_binding = |s: &PhpSite| {
            normalize_runtime_path(&s.executable_path) == executable
                && normalize_runtime_path(&s.docroot) == root
        };
        if !change.allow_duplicate && !existing.is_some_and(same_binding) {
            if let Some(other) = others.find(|s| same_binding(s)) {
                return Err(ApplicationError::PhpSiteAlreadySaved {
                    site_id: other.id.clone(),
                    label: other.name.clone(),
                });
            }
        }
        Ok(())
    }

    pub fn validate_php_site_approval(&self, plan: &ChangePlan) -> Result<(), ApplicationError> {
        if hash_plan(plan)? != plan.plan_hash {
            return Err(ApplicationError::PlanTampered);
        }
        let snapshot = self.store.load()?;
        if hash_snapshot(&snapshot)? != plan.snapshot_hash {
            return Err(ApplicationError::StateChanged);
        }
        self.check_php_site(&snapshot, plan)
    }

    pub fn apply_php_site(
        &self,
        plan: &ChangePlan,
        token: Option<&ConfirmationToken>,
    ) -> Result<OperationReceipt, ApplicationError> {
        if !plan.request.action.is_php_site() {
            return Err(ApplicationError::UnsupportedChangeAction);
        }
        let (mut snapshot, replay) = self.prepare_change(plan, token)?;
        if let Some(receipt) = replay {
            return Ok(receipt);
        }
        let site = &plan
            .php_site
            .as_ref()
            .ok_or(ApplicationError::PlanTampered)?
            .site;
        if plan.request.action == ChangeAction::RemoveSite {
            snapshot.php_sites.retain(|s| s.id != site.id);
        } else if let Some(saved) = snapshot.php_sites.iter_mut().find(|s| s.id == site.id) {
            saved.clone_from(site);
        } else {
            snapshot.php_sites.push(site.clone());
        }
        let operation_id = Uuid::new_v4().to_string();
        update_snapshot_after_change(
            &mut snapshot,
            &plan.request,
            operation_id.clone(),
            operation_action(&plan.request.action)?,
            plan.plan_id.clone(),
            unix_epoch_iso(now_epoch_seconds()),
            plan.plan_hash.clone(),
        )?;
        self.store.save(&snapshot)?;
        Ok(OperationReceipt {
            operation_id,
            status: OperationStatus::Succeeded,
        })
    }
}
