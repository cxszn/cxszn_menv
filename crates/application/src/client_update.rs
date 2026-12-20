use crate::{hash_bytes, ApplicationError, PLAN_TTL_SECONDS};
use cxszn_menv_ports::PortError;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use uuid::Uuid;

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UpdateAction {
    Download,
    Install,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadedUpdate {
    pub path: PathBuf,
    pub operation_id: String,
}

/// One process-local update plan, containing the native side's verified metadata.
pub struct ClientUpdates<P: Clone> {
    session: Mutex<Option<UpdateSession<P>>>,
}

impl<P: Clone> Default for ClientUpdates<P> {
    fn default() -> Self {
        Self {
            session: Mutex::new(None),
        }
    }
}

struct UpdateSession<P> {
    plan_id: String,
    plan: P,
    state: UpdateState,
    download_confirmation: Option<Confirmation>,
    install_confirmation: Option<Confirmation>,
}

enum UpdateState {
    Ready,
    Downloading(Arc<AtomicBool>),
    Downloaded(DownloadedUpdate),
    Installing,
    Installed(DownloadedUpdate),
}

struct Confirmation {
    token_hash: String,
    idempotency_key: String,
    expires_at: Instant,
}

impl<P> UpdateSession<P> {
    fn find<'a>(
        session: &'a mut Option<Self>,
        plan_id: &str,
    ) -> Result<&'a mut Self, ApplicationError> {
        session
            .as_mut()
            .filter(|session| session.plan_id == plan_id)
            .ok_or(ApplicationError::OperationNotFound)
    }
}

impl Confirmation {
    fn validate(
        confirmation: Option<&Self>,
        token: &str,
        idempotency_key: &str,
    ) -> Result<(), ApplicationError> {
        if token.is_empty() {
            return Err(ApplicationError::ConfirmationRequired);
        }
        let confirmation = confirmation.ok_or(ApplicationError::ConfirmationInvalid)?;
        if token.len() > 128
            || confirmation.idempotency_key != idempotency_key
            || confirmation.token_hash != hash_bytes(token.as_bytes())
        {
            return Err(ApplicationError::ConfirmationInvalid);
        }
        if confirmation.expires_at <= Instant::now() {
            return Err(ApplicationError::PlanExpired);
        }
        Ok(())
    }
}

impl<P: Clone> ClientUpdates<P> {
    fn lock(&self) -> Result<MutexGuard<'_, Option<UpdateSession<P>>>, ApplicationError> {
        self.session.lock().map_err(|_| {
            PortError::Platform("client update session lock is poisoned".into()).into()
        })
    }

    pub fn replace(&self, plan: Option<P>) -> Result<Option<String>, ApplicationError> {
        let mut session = self.lock()?;
        if session.as_ref().is_some_and(|current| {
            matches!(
                current.state,
                UpdateState::Downloading(_) | UpdateState::Installing
            )
        }) {
            return Err(ApplicationError::OperationBusy);
        }
        *session = plan.map(|plan| UpdateSession {
            plan_id: Uuid::new_v4().to_string(),
            plan,
            state: UpdateState::Ready,
            download_confirmation: None,
            install_confirmation: None,
        });
        Ok(session.as_ref().map(|session| session.plan_id.clone()))
    }

    /// Called by the trusted host after the user approves the displayed action.
    pub fn confirm(
        &self,
        plan_id: &str,
        action: UpdateAction,
        idempotency_key: &str,
    ) -> Result<String, ApplicationError> {
        if idempotency_key.trim().is_empty() {
            return Err(ApplicationError::MissingIdempotencyKey);
        }
        let mut current = self.lock()?;
        let session = UpdateSession::find(&mut current, plan_id)?;
        let confirmation = match (action, &session.state) {
            (UpdateAction::Download, UpdateState::Ready) => &mut session.download_confirmation,
            (UpdateAction::Install, UpdateState::Downloaded(_)) => {
                &mut session.install_confirmation
            }
            (_, UpdateState::Downloading(_) | UpdateState::Installing) => {
                return Err(ApplicationError::OperationBusy)
            }
            _ => return Err(ApplicationError::StateChanged),
        };
        let token = Uuid::new_v4().to_string();
        *confirmation = Some(Confirmation {
            token_hash: hash_bytes(token.as_bytes()),
            idempotency_key: idempotency_key.to_owned(),
            expires_at: Instant::now() + Duration::from_secs(PLAN_TTL_SECONDS),
        });
        Ok(token)
    }

    pub fn download(
        &self,
        plan_id: &str,
        token: &str,
        idempotency_key: &str,
        apply: impl FnOnce(&P, &AtomicBool) -> Result<PathBuf, ApplicationError>,
    ) -> Result<DownloadedUpdate, ApplicationError> {
        let cancelled = Arc::new(AtomicBool::new(false));
        let plan = {
            let mut current = self.lock()?;
            let session = UpdateSession::find(&mut current, plan_id)?;
            Confirmation::validate(
                session.download_confirmation.as_ref(),
                token,
                idempotency_key,
            )?;
            match &session.state {
                UpdateState::Downloaded(receipt) | UpdateState::Installed(receipt) => {
                    return Ok(receipt.clone())
                }
                UpdateState::Ready => {}
                _ => return Err(ApplicationError::OperationBusy),
            }
            session.state = UpdateState::Downloading(cancelled.clone());
            session.plan.clone()
        };

        let result = apply(&plan, &cancelled);
        let mut current = self.lock()?;
        let session = UpdateSession::find(&mut current, plan_id)?;
        session.state = UpdateState::Ready;
        let path = result?;
        if cancelled.load(Ordering::Acquire) {
            return Err(ApplicationError::ArtifactInstallFailed {
                code: "OPERATION_CANCELLED".into(),
                message: "客户端更新下载已取消。".into(),
                retryable: true,
            });
        }
        let receipt = DownloadedUpdate {
            path,
            operation_id: Uuid::new_v4().to_string(),
        };
        session.state = UpdateState::Downloaded(receipt.clone());
        Ok(receipt)
    }

    pub fn cancel(&self, plan_id: &str) -> Result<(), ApplicationError> {
        let mut current = self.lock()?;
        let session = UpdateSession::find(&mut current, plan_id)?;
        match &session.state {
            UpdateState::Downloading(cancelled) => cancelled.store(true, Ordering::Release),
            UpdateState::Installing | UpdateState::Installed(_) => {
                return Err(ApplicationError::OperationNotCancellable)
            }
            _ => {}
        }
        session.download_confirmation = None;
        session.install_confirmation = None;
        Ok(())
    }

    /// The adapter returns `Ok(())` as soon as it has successfully spawned the installer.
    pub fn install(
        &self,
        plan_id: &str,
        token: &str,
        idempotency_key: &str,
        apply: impl FnOnce(&P) -> Result<(), ApplicationError>,
    ) -> Result<(), ApplicationError> {
        let (plan, receipt) = {
            let mut current = self.lock()?;
            let session = UpdateSession::find(&mut current, plan_id)?;
            Confirmation::validate(
                session.install_confirmation.as_ref(),
                token,
                idempotency_key,
            )?;
            let receipt = match &session.state {
                UpdateState::Downloaded(receipt) => receipt.clone(),
                UpdateState::Installed(_) => return Ok(()),
                UpdateState::Ready => return Err(ApplicationError::StateChanged),
                _ => return Err(ApplicationError::OperationBusy),
            };
            session.state = UpdateState::Installing;
            (session.plan.clone(), receipt)
        };

        let result = apply(&plan);
        let mut current = self.lock()?;
        let session = UpdateSession::find(&mut current, plan_id)?;
        session.state = if result.is_ok() {
            UpdateState::Installed(receipt)
        } else {
            UpdateState::Downloaded(receipt)
        };
        result
    }

    pub fn downloaded_plan(&self, plan_id: &str) -> Result<P, ApplicationError> {
        let mut current = self.lock()?;
        let session = UpdateSession::find(&mut current, plan_id)?;
        match session.state {
            UpdateState::Downloaded(_) | UpdateState::Installed(_) => Ok(session.plan.clone()),
            _ => Err(ApplicationError::StateChanged),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone)]
    struct VerifiedPlan;

    fn plan() -> (ClientUpdates<VerifiedPlan>, String) {
        let updates = ClientUpdates::default();
        let id = updates.replace(Some(VerifiedPlan)).unwrap().unwrap();
        (updates, id)
    }

    fn installer_path() -> PathBuf {
        PathBuf::from("installer.exe")
    }

    #[test]
    fn issued_confirmation_binds_plan_action_and_key() {
        let (updates, old_id) = plan();
        let old_token = updates
            .confirm(&old_id, UpdateAction::Download, "download")
            .unwrap();
        let id = updates.replace(Some(VerifiedPlan)).unwrap().unwrap();
        assert!(matches!(
            updates.confirm(&id, UpdateAction::Install, "install"),
            Err(ApplicationError::StateChanged)
        ));
        let token = updates
            .confirm(&id, UpdateAction::Download, "download")
            .unwrap();
        assert!(matches!(
            updates.download(&old_id, &token, "download", |_, _| unreachable!()),
            Err(ApplicationError::OperationNotFound)
        ));
        for (bound_token, key) in [(&old_token, "download"), (&token, "wrong-key")] {
            assert!(matches!(
                updates.download(&id, bound_token, key, |_, _| unreachable!()),
                Err(ApplicationError::ConfirmationInvalid)
            ));
        }
        updates
            .download(&id, &token, "download", |_, _| Ok(installer_path()))
            .unwrap();
        let install = updates
            .confirm(&id, UpdateAction::Install, "download")
            .unwrap();
        assert!(matches!(
            updates.install(&id, &token, "download", |_| unreachable!()),
            Err(ApplicationError::ConfirmationInvalid)
        ));
        assert!(matches!(
            updates.download(&id, &install, "download", |_, _| unreachable!()),
            Err(ApplicationError::ConfirmationInvalid)
        ));
    }

    #[test]
    fn expired_confirmation_cannot_run_or_replay() {
        let (updates, id) = plan();
        let token = updates
            .confirm(&id, UpdateAction::Download, "download")
            .unwrap();
        updates
            .download(&id, &token, "download", |_, _| Ok(installer_path()))
            .unwrap();
        updates
            .session
            .lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .download_confirmation
            .as_mut()
            .unwrap()
            .expires_at = Instant::now();
        assert!(matches!(
            updates.download(&id, &token, "download", |_, _| unreachable!()),
            Err(ApplicationError::PlanExpired)
        ));
    }

    #[test]
    fn cancel_revokes_unstarted_download_and_install_approvals() {
        let (updates, id) = plan();
        let token = updates
            .confirm(&id, UpdateAction::Download, "download")
            .unwrap();
        updates.cancel(&id).unwrap();
        assert!(matches!(
            updates.download(&id, &token, "download", |_, _| unreachable!()),
            Err(ApplicationError::ConfirmationInvalid)
        ));
        let token = updates
            .confirm(&id, UpdateAction::Download, "download")
            .unwrap();
        updates
            .download(&id, &token, "download", |_, _| Ok(installer_path()))
            .unwrap();
        let token = updates
            .confirm(&id, UpdateAction::Install, "install")
            .unwrap();
        updates.cancel(&id).unwrap();
        assert!(matches!(
            updates.install(&id, &token, "install", |_| unreachable!()),
            Err(ApplicationError::ConfirmationInvalid)
        ));
        updates.downloaded_plan(&id).unwrap();
    }

    #[test]
    fn cancel_signals_in_flight_download_and_does_not_publish_receipt() {
        let (updates, id) = plan();
        let token = updates
            .confirm(&id, UpdateAction::Download, "download")
            .unwrap();
        let result = std::thread::scope(|threads| {
            let (started, wait_started) = std::sync::mpsc::channel();
            let (finish, wait_finish) = std::sync::mpsc::channel();
            let (updates, id, token) = (&updates, id.as_str(), token.as_str());
            let operation = threads.spawn(move || {
                updates.download(id, token, "download", |_, cancelled| {
                    started.send(()).unwrap();
                    wait_finish.recv_timeout(Duration::from_secs(5)).unwrap();
                    assert!(cancelled.load(Ordering::Acquire));
                    Ok(installer_path())
                })
            });
            wait_started.recv_timeout(Duration::from_secs(5)).unwrap();
            assert_eq!(updates.replace(None), Err(ApplicationError::OperationBusy));
            assert!(matches!(
                updates.download(id, token, "download", |_, _| unreachable!()),
                Err(ApplicationError::OperationBusy)
            ));
            updates.cancel(id).unwrap();
            assert_eq!(updates.replace(None), Err(ApplicationError::OperationBusy));
            finish.send(()).unwrap();
            operation.join().unwrap()
        });
        assert!(
            matches!(result, Err(ApplicationError::ArtifactInstallFailed { code, .. }) if code == "OPERATION_CANCELLED")
        );
        assert!(updates.downloaded_plan(&id).is_err());
        let token = updates
            .confirm(&id, UpdateAction::Download, "download")
            .unwrap();
        updates
            .download(&id, &token, "download", |_, _| Ok(installer_path()))
            .unwrap();
    }

    #[test]
    fn failed_apply_can_retry_but_success_replays_without_effects() {
        let (updates, id) = plan();
        assert!(updates.downloaded_plan(&id).is_err());
        let download = updates
            .confirm(&id, UpdateAction::Download, "download")
            .unwrap();
        assert!(matches!(
            updates.download(&id, &download, "download", |_, _| Err(
                ApplicationError::StateChanged
            )),
            Err(ApplicationError::StateChanged)
        ));
        let receipt = updates
            .download(&id, &download, "download", |_, _| Ok(installer_path()))
            .unwrap();
        let replay = updates
            .download(&id, &download, "download", |_, _| unreachable!())
            .unwrap();
        assert_eq!(receipt.operation_id, replay.operation_id);
        assert_eq!(replay.path, installer_path());

        let install = updates
            .confirm(&id, UpdateAction::Install, "install")
            .unwrap();
        assert_eq!(
            updates.install(&id, &install, "install", |_| {
                assert_eq!(
                    updates.cancel(&id),
                    Err(ApplicationError::OperationNotCancellable)
                );
                assert_eq!(updates.replace(None), Err(ApplicationError::OperationBusy));
                assert_eq!(
                    updates.install(&id, &install, "install", |_| unreachable!()),
                    Err(ApplicationError::OperationBusy)
                );
                Err(ApplicationError::StateChanged)
            }),
            Err(ApplicationError::StateChanged)
        );
        updates
            .install(&id, &install, "install", |_| Ok(()))
            .unwrap();
        updates
            .install(&id, &install, "install", |_| unreachable!())
            .unwrap();
        assert!(updates
            .confirm(&id, UpdateAction::Install, "new-install")
            .is_err());
    }
}
