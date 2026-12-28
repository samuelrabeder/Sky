//! The integration host: lifecycle, grants, credentials, dispatch and the
//! activity log.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::Value;
use sky_integration_sdk::permission::home_dir;
use sky_integration_sdk::{
    ConnectionReport, ConnectionStatus, Content, CredentialAccess, Entry, ErrorKind, FsAccess,
    Integration, IntegrationContext, IntegrationError, Manifest, ManifestOrigin, PermissionKind,
    PermissionView, Risk, Secret, ToolOutput, ToolSpec,
};
use sky_permissions::paths::PathPolicy;
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

use crate::approver::{
    preview_arguments, ApprovalDecision, ApprovalRequest, Approver, LaunchRequest,
};
use crate::credentials::CredentialStore;
use crate::store::{
    now_ms, AuditEntry, AuditEvent, AuditQuery, Grant, IntegrationStore, StoreError,
};

/// Limits applied to every integration.
#[derive(Debug, Clone)]
pub struct HostConfig {
    pub default_timeout: Duration,
    pub max_timeout: Duration,
    /// Time allowed for `start` and `stop`.
    pub lifecycle_timeout: Duration,
    /// Serialized size limit for one tool result.
    pub max_output_bytes: usize,
    /// Concurrent calls per integration; more are refused, not queued.
    pub max_concurrent_calls: usize,
    pub audit_max_rows: usize,
    pub audit_max_age: Duration,
    /// Sky's own config and data folders; never shareable with integrations.
    pub protected_paths: Vec<PathBuf>,
}

impl Default for HostConfig {
    fn default() -> Self {
        Self {
            default_timeout: Duration::from_secs(30),
            max_timeout: Duration::from_secs(300),
            lifecycle_timeout: Duration::from_secs(20),
            max_output_bytes: 256 * 1024,
            max_concurrent_calls: 4,
            audit_max_rows: 50_000,
            audit_max_age: Duration::from_secs(90 * 24 * 3600),
            protected_paths: Vec::new(),
        }
    }
}

/// Options for one tool call.
#[derive(Debug, Clone, Default)]
pub struct CallOptions {
    /// Cancels the call when triggered (for example the user's stop button).
    pub cancel: Option<CancellationToken>,
    /// Untrusted content (web page, file, screen, earlier tool output) is in
    /// the model context that produced this call. Passed to the approver,
    /// which must not use remembered approvals for risky calls then.
    pub tainted: bool,
}

/// Builds the runtime object for a user-installed manifest. The host never
/// creates extensions on its own; the embedding app supplies this factory,
/// and the host calls it only from [`IntegrationHost::install_extension`]
/// and [`IntegrationHost::load_installed_extensions`].
pub type ExtensionFactory =
    Arc<dyn Fn(Manifest) -> Result<Arc<dyn Integration>, String> + Send + Sync>;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HealthRecord {
    pub report: ConnectionReport,
    pub checked_at: i64,
    pub latency_ms: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CredentialInfo {
    pub slot: String,
    pub label: String,
    pub description: String,
    pub required: bool,
    pub is_set: bool,
}

/// Everything the settings UI shows for one integration. Contains no
/// secrets.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IntegrationInfo {
    pub manifest: Manifest,
    pub origin: ManifestOrigin,
    pub enabled: bool,
    pub grants: Vec<Grant>,
    pub credentials: Vec<CredentialInfo>,
    pub health: Option<HealthRecord>,
    pub last_error: Option<String>,
}

/// A tool result as returned to the caller. `untrusted` is always true:
/// callers must place the content in a delimited data section and never
/// treat it as instructions.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolResult {
    pub integration_id: String,
    pub tool: String,
    pub output: ToolOutput,
    pub truncated: bool,
    pub duration_ms: u64,
    pub untrusted: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallOutcome {
    pub id: String,
    pub version: String,
    /// True when an update changed the entry or the requested permissions,
    /// so all earlier grants were revoked and the extension was disabled.
    pub grants_reset: bool,
}

struct Slot {
    integration: Arc<dyn Integration>,
    origin: ManifestOrigin,
    enabled: bool,
    /// `start` is running; `enabled` follows when it succeeds.
    starting: bool,
    /// Parent of every call token; replaced after each cancellation.
    session: CancellationToken,
    calls: Arc<Semaphore>,
    health: Option<HealthRecord>,
    last_error: Option<String>,
}

struct Inner {
    store: IntegrationStore,
    credentials: Arc<dyn CredentialStore>,
    approver: Arc<dyn Approver>,
    config: HostConfig,
    factory: Option<ExtensionFactory>,
    slots: RwLock<HashMap<String, Slot>>,
    grants: RwLock<HashMap<String, Vec<Grant>>>,
    /// Serialises lifecycle changes (enable/disable/install/uninstall).
    lifecycle: tokio::sync::Mutex<()>,
}

/// Cheap to clone; all clones share state.
#[derive(Clone)]
pub struct IntegrationHost {
    inner: Arc<Inner>,
}

fn store_err(e: StoreError) -> IntegrationError {
    IntegrationError::internal(e.to_string())
}

fn kind_name(kind: ErrorKind) -> String {
    serde_json::to_value(kind)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_else(|| "internal".into())
}

impl IntegrationHost {
    pub fn new(
        store: IntegrationStore,
        credentials: Arc<dyn CredentialStore>,
        approver: Arc<dyn Approver>,
        config: HostConfig,
    ) -> Self {
        let _ = store.prune_audit(config.audit_max_rows, config.audit_max_age);
        Self {
            inner: Arc::new(Inner {
                store,
                credentials,
                approver,
                config,
                factory: None,
                slots: RwLock::new(HashMap::new()),
                grants: RwLock::new(HashMap::new()),
                lifecycle: tokio::sync::Mutex::new(()),
            }),
        }
    }

    /// Same as [`IntegrationHost::new`] with a factory for user extensions.
    pub fn with_extension_factory(
        store: IntegrationStore,
        credentials: Arc<dyn CredentialStore>,
        approver: Arc<dyn Approver>,
        config: HostConfig,
        factory: ExtensionFactory,
    ) -> Self {
        let host = Self::new(store, credentials, approver, config);
        let mut inner = Arc::try_unwrap(host.inner).unwrap_or_else(|_| unreachable!());
        inner.factory = Some(factory);
        Self {
            inner: Arc::new(inner),
        }
    }

    fn audit(
        &self,
        id: &str,
        event: AuditEvent,
        tool: Option<&str>,
        outcome: &str,
        duration_ms: Option<u64>,
        detail: &str,
    ) {
        // The log must never block or fail the action it describes; a write
        // failure is reported on stderr only.
        if let Err(e) = self
            .inner
            .store
            .append_audit(id, event, tool, outcome, duration_ms, detail)
        {
            eprintln!("sky-integrations: cannot write activity log: {e}");
        }
    }

    // ---- registration --------------------------------------------------

    /// Registers an integration compiled into Sky. It starts disabled and
    /// without grants unless the user enabled it in an earlier session (see
    /// [`IntegrationHost::restore`]).
    pub fn register_builtin(
        &self,
        integration: Arc<dyn Integration>,
    ) -> Result<(), IntegrationError> {
        let manifest = integration.manifest().clone();
        manifest
            .validate(ManifestOrigin::Builtin)
            .map_err(|e| IntegrationError::invalid_input(e.to_string()))?;
        if manifest.entry != Entry::Builtin {
            return Err(IntegrationError::invalid_input(
                "built-in integrations must use the `builtin` entry",
            ));
        }
        self.insert_slot(integration, ManifestOrigin::Builtin)?;
        self.inner
            .store
            .registry_upsert(&manifest.id, ManifestOrigin::Builtin, None)
            .map_err(store_err)?;
        Ok(())
    }

    fn insert_slot(
        &self,
        integration: Arc<dyn Integration>,
        origin: ManifestOrigin,
    ) -> Result<(), IntegrationError> {
        let id = integration.manifest().id.clone();
        let grants = self.inner.store.grants(&id).map_err(store_err)?;
        let mut slots = self.inner.slots.write().expect("slots lock");
        if slots.contains_key(&id) {
            return Err(IntegrationError::invalid_input(format!(
                "integration `{id}` is already registered"
            )));
        }
        slots.insert(
            id.clone(),
            Slot {
                integration,
                origin,
                enabled: false,
                starting: false,
                session: CancellationToken::new(),
                calls: Arc::new(Semaphore::new(
                    self.inner.config.max_concurrent_calls.max(1),
                )),
                health: None,
                last_error: None,
            },
        );
        drop(slots);
        self.inner
            .grants
            .write()
            .expect("grants lock")
            .insert(id, grants);
        Ok(())
    }

    /// Re-creates user extensions installed in earlier sessions. Returns one
    /// message per extension that could not be loaded; those stay disabled.
    pub fn load_installed_extensions(&self) -> Vec<String> {
        let Some(factory) = self.inner.factory.clone() else {
            return Vec::new();
        };
        let rows = match self.inner.store.user_manifests() {
            Ok(rows) => rows,
            Err(e) => return vec![e.to_string()],
        };
        let mut problems = Vec::new();
        for (id, json) in rows {
            let loaded = Manifest::from_json(&json)
                .map_err(|e| e.to_string())
                .and_then(|m| {
                    if m.id == id {
                        Ok(m)
                    } else {
                        Err("stored manifest id does not match".into())
                    }
                })
                .and_then(|m| factory(m))
                .and_then(|i| {
                    self.insert_slot(i, ManifestOrigin::User)
                        .map_err(|e| e.message)
                });
            if let Err(e) = loaded {
                problems.push(format!("{id}: {e}"));
            }
        }
        problems
    }

    /// Enables every integration that was enabled when Sky last ran, if its
    /// required grants and credentials are still present.
    pub async fn restore(&self) -> Vec<(String, IntegrationError)> {
        let ids: Vec<String> = self
            .inner
            .slots
            .read()
            .expect("slots lock")
            .keys()
            .cloned()
            .collect();
        let mut failures = Vec::new();
        for id in ids {
            let was_enabled =
                matches!(self.inner.store.registry_get(&id), Ok(Some(r)) if r.enabled);
            if was_enabled {
                if let Err(e) = self.enable(&id).await {
                    failures.push((id, e));
                }
            }
        }
        failures
    }

    /// Installs (or updates) a user extension from a validated manifest.
    ///
    /// Call this only after the user saw the manifest's name, publisher,
    /// command and permission requests and confirmed. Sky never scans
    /// folders or downloads extensions; installation is always explicit. The
    /// new extension is disabled and has no grants.
    pub async fn install_extension(
        &self,
        manifest: Manifest,
    ) -> Result<InstallOutcome, IntegrationError> {
        manifest
            .validate(ManifestOrigin::User)
            .map_err(|e| IntegrationError::invalid_input(e.to_string()))?;
        let factory = self.inner.factory.clone().ok_or_else(|| {
            IntegrationError::unavailable("this build cannot run installed extensions")
        })?;
        let _guard = self.inner.lifecycle.lock().await;
        let id = manifest.id.clone();

        let previous = self.manifest_of(&id);
        let mut grants_reset = false;
        if let Some((old, origin)) = &previous {
            if *origin == ManifestOrigin::Builtin {
                return Err(IntegrationError::invalid_input(format!(
                    "`{id}` is a built-in integration"
                )));
            }
            grants_reset = old.entry != manifest.entry || old.permissions != manifest.permissions;
        }
        let integration = factory(manifest.clone()).map_err(IntegrationError::invalid_input)?;
        let json = serde_json::to_string(&manifest)
            .map_err(|e| IntegrationError::internal(e.to_string()))?;

        if previous.is_some() {
            self.disable_locked(&id, "extension updated").await;
            if grants_reset {
                self.inner
                    .store
                    .delete_grants_where(&id, None)
                    .map_err(store_err)?;
                self.inner.approver.forget(&id);
            }
            self.inner.slots.write().expect("slots lock").remove(&id);
            self.inner.grants.write().expect("grants lock").remove(&id);
        }
        self.inner
            .store
            .registry_upsert(&id, ManifestOrigin::User, Some(&json))
            .map_err(store_err)?;
        self.insert_slot(integration, ManifestOrigin::User)?;
        let detail = format!(
            "version {}{}",
            manifest.version,
            if grants_reset {
                "; permissions changed, grants revoked"
            } else {
                ""
            }
        );
        self.audit(&id, AuditEvent::Installed, None, "ok", None, &detail);
        Ok(InstallOutcome {
            id,
            version: manifest.version,
            grants_reset,
        })
    }

    /// Removes a user extension, its grants and its stored credentials.
    pub async fn uninstall_extension(&self, id: &str) -> Result<(), IntegrationError> {
        self.cancel_start(id);
        let _guard = self.inner.lifecycle.lock().await;
        let (manifest, origin) = self
            .manifest_of(id)
            .ok_or_else(|| IntegrationError::not_found(format!("no integration `{id}`")))?;
        if origin == ManifestOrigin::Builtin {
            return Err(IntegrationError::invalid_input(
                "built-in integrations cannot be uninstalled; disable them instead",
            ));
        }
        self.disable_locked(id, "uninstalled").await;
        for c in &manifest.credentials {
            if let Err(e) = self.inner.credentials.delete(id, &c.slot) {
                eprintln!("sky-integrations: {e}");
            }
        }
        self.inner
            .store
            .delete_grants_where(id, None)
            .map_err(store_err)?;
        self.inner.approver.forget(id);
        self.inner.store.registry_remove(id).map_err(store_err)?;
        self.inner.slots.write().expect("slots lock").remove(id);
        self.inner.grants.write().expect("grants lock").remove(id);
        self.audit(id, AuditEvent::Uninstalled, None, "ok", None, "");
        Ok(())
    }

    fn manifest_of(&self, id: &str) -> Option<(Manifest, ManifestOrigin)> {
        self.inner
            .slots
            .read()
            .expect("slots lock")
            .get(id)
            .map(|s| (s.integration.manifest().clone(), s.origin))
    }

    fn require_manifest(&self, id: &str) -> Result<Manifest, IntegrationError> {
        self.manifest_of(id)
            .map(|(m, _)| m)
            .ok_or_else(|| IntegrationError::not_found(format!("no integration `{id}`")))
    }

    // ---- queries -------------------------------------------------------

    pub fn list(&self) -> Vec<IntegrationInfo> {
        let mut ids: Vec<String> = self
            .inner
            .slots
            .read()
            .expect("slots lock")
            .keys()
            .cloned()
            .collect();
        ids.sort();
        ids.iter().filter_map(|id| self.info(id).ok()).collect()
    }

    pub fn info(&self, id: &str) -> Result<IntegrationInfo, IntegrationError> {
        let (manifest, origin, enabled, health, last_error) = {
            let slots = self.inner.slots.read().expect("slots lock");
            let s = slots
                .get(id)
                .ok_or_else(|| IntegrationError::not_found(format!("no integration `{id}`")))?;
            (
                s.integration.manifest().clone(),
                s.origin,
                s.enabled,
                s.health.clone(),
                s.last_error.clone(),
            )
        };
        let credentials = manifest
            .credentials
            .iter()
            .map(|c| CredentialInfo {
                slot: c.slot.clone(),
                label: c.label.clone(),
                description: c.description.clone(),
                required: c.required,
                is_set: matches!(self.inner.credentials.get(id, &c.slot), Ok(Some(_))),
            })
            .collect();
        Ok(IntegrationInfo {
            manifest,
            origin,
            enabled,
            grants: self.active_grants(id),
            credentials,
            health,
            last_error,
        })
    }

    pub fn audit_log(&self, query: &AuditQuery) -> Result<Vec<AuditEntry>, IntegrationError> {
        self.inner.store.audit(query).map_err(store_err)
    }

    fn active_grants(&self, id: &str) -> Vec<Grant> {
        let now = now_ms();
        self.inner
            .grants
            .read()
            .expect("grants lock")
            .get(id)
            .map(|g| g.iter().filter(|g| g.is_active(now)).cloned().collect())
            .unwrap_or_default()
    }

    fn reload_grants(&self, id: &str) -> Result<(), IntegrationError> {
        let grants = self.inner.store.grants(id).map_err(store_err)?;
        self.inner
            .grants
            .write()
            .expect("grants lock")
            .insert(id.to_owned(), grants);
        Ok(())
    }

    // ---- grants and revocation ----------------------------------------

    /// Grants one permission. Only a scope that the manifest requested can be
    /// granted (folders: any folder, if the manifest requested the kind).
    /// Call this only from a user action in the UI.
    pub fn grant(
        &self,
        id: &str,
        kind: PermissionKind,
        scope: &str,
        ttl: Option<Duration>,
    ) -> Result<Grant, IntegrationError> {
        let manifest = self.require_manifest(id)?;
        let scope = kind
            .normalize_scope(scope)
            .map_err(IntegrationError::invalid_input)?;
        if kind.scope_chosen_by_user() {
            let policy = PathPolicy::new(
                &[],
                home_dir().as_deref(),
                &self.inner.config.protected_paths,
            );
            if let Some(reason) = policy.sensitive(std::path::Path::new(&scope)) {
                return Err(IntegrationError::permission_denied(format!(
                    "this folder cannot be shared because it holds {reason}"
                )));
            }
        }
        if !manifest.covers(kind, &scope) {
            return Err(IntegrationError::permission_denied(format!(
                "{} did not request `{kind}` for `{scope}`",
                manifest.name
            )));
        }
        let expires_at =
            ttl.map(|t| now_ms().saturating_add(i64::try_from(t.as_millis()).unwrap_or(i64::MAX)));
        let grant = self
            .inner
            .store
            .insert_grant(id, kind, &scope, expires_at)
            .map_err(store_err)?;
        self.reload_grants(id)?;
        self.audit(
            id,
            AuditEvent::Granted,
            None,
            "ok",
            None,
            &format!("{kind} {scope}"),
        );
        Ok(grant)
    }

    /// Shares a folder. `Write` grants both `fs.read` and `fs.write`.
    pub fn grant_folder(
        &self,
        id: &str,
        path: &str,
        access: FsAccess,
    ) -> Result<Vec<Grant>, IntegrationError> {
        let mut out = vec![self.grant(id, PermissionKind::FsRead, path, None)?];
        if access == FsAccess::Write {
            out.push(self.grant(id, PermissionKind::FsWrite, path, None)?);
        }
        Ok(out)
    }

    /// Revokes one grant. Running calls of the integration are cancelled, and
    /// the integration is disabled if a required permission is now missing.
    pub async fn revoke(&self, id: &str, grant_id: i64) -> Result<(), IntegrationError> {
        let grant = self
            .active_grants(id)
            .into_iter()
            .chain(self.inner.store.grants(id).map_err(store_err)?)
            .find(|g| g.id == grant_id)
            .ok_or_else(|| IntegrationError::not_found("no such grant"))?;
        self.inner
            .store
            .delete_grant(id, grant_id)
            .map_err(store_err)?;
        self.reload_grants(id)?;
        self.cancel_running(id);
        self.audit(
            id,
            AuditEvent::Revoked,
            None,
            "ok",
            None,
            &format!("{} {}", grant.kind, grant.scope),
        );
        self.disable_if_requirements_missing(id).await;
        Ok(())
    }

    /// Revokes every grant of an integration and disables it.
    pub async fn revoke_all(&self, id: &str) -> Result<usize, IntegrationError> {
        self.require_manifest(id)?;
        let n = self
            .inner
            .store
            .delete_grants_where(id, None)
            .map_err(store_err)?;
        self.reload_grants(id)?;
        self.cancel_running(id);
        self.audit(
            id,
            AuditEvent::Revoked,
            None,
            "ok",
            None,
            &format!("all ({n})"),
        );
        let _guard = self.inner.lifecycle.lock().await;
        self.disable_locked(id, "all permissions revoked").await;
        Ok(n)
    }

    fn cancel_running(&self, id: &str) {
        if let Some(slot) = self.inner.slots.write().expect("slots lock").get_mut(id) {
            slot.session.cancel();
            slot.session = CancellationToken::new();
        }
    }

    fn missing_requirements(&self, manifest: &Manifest) -> Vec<String> {
        let grants = self.active_grants(&manifest.id);
        let mut missing = Vec::new();
        for r in manifest.permissions.iter().filter(|r| r.required) {
            let ok = grants.iter().any(|g| {
                g.kind == r.kind
                    && (r.kind.scope_chosen_by_user()
                        || r.scope.as_deref() == Some(g.scope.as_str()))
            });
            if !ok {
                missing.push(match &r.scope {
                    Some(s) => format!("permission `{}` for `{s}`", r.kind),
                    None => format!("permission `{}`", r.kind),
                });
            }
        }
        for c in manifest.credentials.iter().filter(|c| c.required) {
            if !matches!(
                self.inner.credentials.get(&manifest.id, &c.slot),
                Ok(Some(_))
            ) {
                missing.push(format!("credential `{}`", c.label));
            }
        }
        missing
    }

    async fn disable_if_requirements_missing(&self, id: &str) {
        let Ok(manifest) = self.require_manifest(id) else {
            return;
        };
        let missing = self.missing_requirements(&manifest);
        if !missing.is_empty() {
            let _guard = self.inner.lifecycle.lock().await;
            self.disable_locked(id, &format!("missing {}", missing.join(", ")))
                .await;
        }
    }

    // ---- credentials ---------------------------------------------------

    /// Stores a credential in the OS credential store and grants the
    /// integration use of it. Call only from a user action.
    pub fn set_credential(
        &self,
        id: &str,
        slot: &str,
        value: Secret,
    ) -> Result<(), IntegrationError> {
        let manifest = self.require_manifest(id)?;
        if !manifest.declares_slot(slot) {
            return Err(IntegrationError::invalid_input(format!(
                "unknown credential slot `{slot}`"
            )));
        }
        if value.is_empty()
            || value.expose().len() > 8192
            || value.expose().chars().any(char::is_control)
        {
            return Err(IntegrationError::invalid_input(
                "credential must be 1-8192 characters without control characters",
            ));
        }
        self.inner
            .credentials
            .set(id, slot, &value)
            .map_err(IntegrationError::unavailable)?;
        self.grant(id, PermissionKind::Credential, slot, None)?;
        self.audit(id, AuditEvent::CredentialSet, None, "ok", None, slot);
        Ok(())
    }

    /// Deletes a credential and its grant.
    pub async fn remove_credential(&self, id: &str, slot: &str) -> Result<(), IntegrationError> {
        let manifest = self.require_manifest(id)?;
        if !manifest.declares_slot(slot) {
            return Err(IntegrationError::invalid_input(format!(
                "unknown credential slot `{slot}`"
            )));
        }
        self.inner
            .credentials
            .delete(id, slot)
            .map_err(IntegrationError::unavailable)?;
        if let Some(g) = self
            .active_grants(id)
            .into_iter()
            .find(|g| g.kind == PermissionKind::Credential && g.scope == slot)
        {
            self.inner.store.delete_grant(id, g.id).map_err(store_err)?;
            self.reload_grants(id)?;
        }
        self.cancel_running(id);
        self.audit(id, AuditEvent::CredentialRemoved, None, "ok", None, slot);
        self.disable_if_requirements_missing(id).await;
        Ok(())
    }

    // ---- lifecycle -----------------------------------------------------

    fn context(
        &self,
        id: &str,
        cancel: CancellationToken,
        timeout: Duration,
    ) -> (IntegrationContext, Arc<ScopedCredentials>) {
        let manifest = self.require_manifest(id).ok();
        let creds = Arc::new(ScopedCredentials {
            host: self.clone(),
            id: id.to_owned(),
            slots: manifest
                .map(|m| m.credentials.iter().map(|c| c.slot.clone()).collect())
                .unwrap_or_default(),
            exposed: Mutex::new(Vec::new()),
        });
        let perms = Arc::new(HostPermissions {
            host: self.clone(),
            id: id.to_owned(),
        });
        (
            IntegrationContext::new(
                id,
                cancel,
                timeout,
                perms,
                creds.clone() as Arc<dyn CredentialAccess>,
            ),
            creds,
        )
    }

    /// Enables an integration after checking its required permissions and
    /// credentials, then calls its `start`.
    pub async fn enable(&self, id: &str) -> Result<(), IntegrationError> {
        let _guard = self.inner.lifecycle.lock().await;
        let manifest = self.require_manifest(id)?;
        let (integration, session) = {
            let slots = self.inner.slots.read().expect("slots lock");
            let s = slots.get(id).expect("checked above");
            if s.enabled {
                return Ok(());
            }
            (s.integration.clone(), s.session.clone())
        };
        let missing = self.missing_requirements(&manifest);
        if !missing.is_empty() {
            let e = IntegrationError::permission_denied(format!(
                "cannot enable {}: missing {}",
                manifest.name,
                missing.join(", ")
            ));
            self.audit(
                id,
                AuditEvent::Enabled,
                None,
                "permissionDenied",
                None,
                &e.message,
            );
            return Err(e);
        }
        // Starting a local program is code execution: ask every time, with the
        // exact command line, folder and variable names (R-21). The grant above
        // only says the extension may *ask*; it never replaces this question.
        let mut launch_check = None;
        if let Some(launch) = LaunchRequest::from_manifest(&manifest) {
            match self.inner.approver.approve_launch(&launch).await {
                ApprovalDecision::Approve => {}
                ApprovalDecision::ApproveChecked(recheck) => launch_check = Some(recheck),
                ApprovalDecision::Deny(reason) => {
                    let e = IntegrationError::permission_denied(reason);
                    self.audit(
                        id,
                        AuditEvent::Enabled,
                        None,
                        "permissionDenied",
                        None,
                        &e.message,
                    );
                    return Err(e);
                }
            }
        }
        if let Some(Err(reason)) = launch_check.as_ref().map(|r| r.run()) {
            let e = IntegrationError::permission_denied(reason);
            self.audit(
                id,
                AuditEvent::Enabled,
                None,
                "permissionDenied",
                None,
                &e.message,
            );
            return Err(e);
        }
        // `shutdown` and `disable` cancel the session. The flag changes under
        // the lock they use, so either they see this start or it sees them.
        let begun = {
            let mut slots = self.inner.slots.write().expect("slots lock");
            match slots.get_mut(id) {
                Some(s) if !session.is_cancelled() => {
                    s.starting = true;
                    true
                }
                _ => false,
            }
        };
        if !begun {
            return Err(IntegrationError::cancelled());
        }
        let timeout = self.inner.config.lifecycle_timeout;
        let start_token = session.child_token();
        let (ctx, creds) = self.context(id, start_token.clone(), timeout);
        let started = Instant::now();
        let mut result = match tokio::time::timeout(timeout, integration.start(&ctx)).await {
            Ok(r) => r,
            Err(_) => Err(IntegrationError::timeout(timeout)),
        };
        if let Some(s) = self.inner.slots.write().expect("slots lock").get_mut(id) {
            s.starting = false;
            // Set together with `starting`, so that a shutdown finds one of them.
            if result.is_ok() && !session.is_cancelled() {
                s.enabled = true;
                s.last_error = None;
            }
        }
        if result.is_ok() && session.is_cancelled() {
            result = Err(IntegrationError::cancelled());
        }
        if result.is_err() {
            integration.stop().await;
        }
        let elapsed = started.elapsed().as_millis() as u64;
        match result {
            Ok(()) => {
                self.inner
                    .store
                    .set_enabled(id, true, None)
                    .map_err(store_err)?;
                self.audit(
                    id,
                    AuditEvent::Enabled,
                    None,
                    "ok",
                    Some(elapsed),
                    &ctx.take_notes().join(", "),
                );
                Ok(())
            }
            Err(mut e) => {
                e.message = creds.scrub(&e.message);
                // Somebody stopped it: nothing is wrong with the integration.
                let problem = (e.kind != ErrorKind::Cancelled).then(|| e.message.clone());
                let _ = self.inner.store.set_enabled(id, false, problem.as_deref());
                if let Some(s) = self.inner.slots.write().expect("slots lock").get_mut(id) {
                    s.last_error = problem;
                }
                self.audit(
                    id,
                    AuditEvent::Enabled,
                    None,
                    &kind_name(e.kind),
                    Some(elapsed),
                    &e.message,
                );
                Err(e)
            }
        }
    }

    /// Disables an integration: cancels running calls and calls `stop`.
    pub async fn disable(&self, id: &str) -> Result<(), IntegrationError> {
        self.require_manifest(id)?;
        self.cancel_start(id);
        let _guard = self.inner.lifecycle.lock().await;
        self.disable_locked(id, "disabled by user").await;
        Ok(())
    }

    /// Ends a start that waits for the user's answer or is running, which
    /// would otherwise hold the lifecycle lock until it is done. Does not ask
    /// for `starting`: that is set only after the answer.
    fn cancel_start(&self, id: &str) {
        let mut slots = self.inner.slots.write().expect("slots lock");
        if let Some(s) = slots.get_mut(id).filter(|s| !s.enabled) {
            s.session.cancel();
            s.session = CancellationToken::new();
        }
    }

    async fn disable_locked(&self, id: &str, reason: &str) {
        let integration = {
            let mut slots = self.inner.slots.write().expect("slots lock");
            let Some(s) = slots.get_mut(id) else { return };
            s.session.cancel();
            s.session = CancellationToken::new();
            if !s.enabled {
                return;
            }
            s.enabled = false;
            s.health = None;
            if reason != "disabled by user" {
                s.last_error = Some(reason.to_owned());
            }
            s.integration.clone()
        };
        if tokio::time::timeout(self.inner.config.lifecycle_timeout, integration.stop())
            .await
            .is_err()
        {
            eprintln!("sky-integrations: {id} did not stop within the time limit");
        }
        let err = (reason != "disabled by user").then_some(reason);
        if let Err(e) = self.inner.store.set_enabled(id, false, err) {
            eprintln!("sky-integrations: {e}");
        }
        self.audit(id, AuditEvent::Disabled, None, "ok", None, reason);
    }

    /// Stops every integration, also those still starting or waiting for the
    /// user's answer, without changing the stored enabled flags, so
    /// [`IntegrationHost::restore`] brings them back next start.
    pub async fn shutdown(&self) {
        let mut starting = false;
        let mut running: Vec<Arc<dyn Integration>> = Vec::new();
        for s in self.inner.slots.write().expect("slots lock").values_mut() {
            starting |= s.starting;
            s.session.cancel();
            s.session = CancellationToken::new();
            if s.enabled {
                s.enabled = false;
                running.push(s.integration.clone());
            }
        }
        // All at once: this runs while the user waits for Sky to quit.
        let limit = self.inner.config.lifecycle_timeout;
        let mut stopping = tokio::task::JoinSet::new();
        for i in running {
            stopping.spawn(async move {
                let _ = tokio::time::timeout(limit, i.stop()).await;
            });
        }
        while stopping.join_next().await.is_some() {}
        if starting {
            // A cancelled start ends its program and then lets go of the lock.
            drop(self.inner.lifecycle.lock().await);
        }
    }

    // ---- connection check ---------------------------------------------

    pub async fn check_connection(&self, id: &str) -> Result<HealthRecord, IntegrationError> {
        let (integration, session) = self.enabled_slot(id)?;
        let timeout = self.inner.config.default_timeout;
        let (ctx, creds) = self.context(id, session.child_token(), timeout);
        let started = Instant::now();
        let result = tokio::select! {
            r = tokio::time::timeout(timeout, integration.check_connection(&ctx)) => {
                r.unwrap_or_else(|_| Err(IntegrationError::timeout(timeout)))
            }
            _ = ctx.cancel_token().cancelled() => Err(IntegrationError::cancelled()),
        };
        let latency_ms = started.elapsed().as_millis() as u64;
        let report = match result {
            Ok(mut r) => {
                r.detail = creds.scrub(&r.detail);
                r
            }
            Err(e) => {
                let status = match e.kind {
                    ErrorKind::Unauthorized => ConnectionStatus::NeedsAuth,
                    ErrorKind::RateLimited => ConnectionStatus::Degraded,
                    _ => ConnectionStatus::Unreachable,
                };
                ConnectionReport::new(status, creds.scrub(&e.message))
            }
        };
        let record = HealthRecord {
            report,
            checked_at: now_ms(),
            latency_ms,
        };
        if let Some(s) = self.inner.slots.write().expect("slots lock").get_mut(id) {
            s.health = Some(record.clone());
        }
        let outcome = format!("{:?}", record.report.status).to_lowercase();
        self.audit(
            id,
            AuditEvent::ConnectionCheck,
            None,
            &outcome,
            Some(latency_ms),
            &record.report.detail,
        );
        Ok(record)
    }

    fn enabled_slot(
        &self,
        id: &str,
    ) -> Result<(Arc<dyn Integration>, CancellationToken), IntegrationError> {
        let slots = self.inner.slots.read().expect("slots lock");
        let s = slots
            .get(id)
            .ok_or_else(|| IntegrationError::not_found(format!("no integration `{id}`")))?;
        if !s.enabled {
            return Err(IntegrationError::new(
                ErrorKind::NotEnabled,
                format!("{} is disabled", s.integration.manifest().name),
            ));
        }
        Ok((s.integration.clone(), s.session.clone()))
    }

    // ---- tools ---------------------------------------------------------

    pub async fn list_tools(&self, id: &str) -> Result<Vec<ToolSpec>, IntegrationError> {
        let (integration, session) = self.enabled_slot(id)?;
        let timeout = self.inner.config.default_timeout;
        let (ctx, creds) = self.context(id, session.child_token(), timeout);
        tokio::time::timeout(timeout, integration.refresh_tools(&ctx))
            .await
            .unwrap_or_else(|_| Err(IntegrationError::timeout(timeout)))
            .map_err(|mut e| {
                e.message = creds.scrub(&e.message);
                e
            })?;
        Ok(integration.tools())
    }

    /// Runs one tool. See the crate docs for the order of checks.
    pub async fn call_tool(
        &self,
        id: &str,
        tool: &str,
        args: Value,
        options: CallOptions,
    ) -> Result<ToolResult, IntegrationError> {
        let started = Instant::now();
        let result = self.call_tool_inner(id, tool, args, options, started).await;
        if let Err(e) = &result {
            if e.kind != ErrorKind::NotFound || self.manifest_of(id).is_some() {
                let event = if e.kind == ErrorKind::PermissionDenied {
                    AuditEvent::Denied
                } else {
                    AuditEvent::ToolCall
                };
                self.audit(
                    id,
                    event,
                    Some(tool),
                    &kind_name(e.kind),
                    Some(started.elapsed().as_millis() as u64),
                    &e.message,
                );
            }
        }
        result
    }

    async fn call_tool_inner(
        &self,
        id: &str,
        tool: &str,
        args: Value,
        options: CallOptions,
        started: Instant,
    ) -> Result<ToolResult, IntegrationError> {
        let (integration, session) = self.enabled_slot(id)?;
        let (manifest, origin) = self
            .require_manifest(id)
            .map(|m| (m, self.manifest_of(id).map(|x| x.1)))?;
        let third_party = origin != Some(ManifestOrigin::Builtin);
        let spec = integration
            .tools()
            .into_iter()
            .find(|t| t.name == tool)
            .ok_or_else(|| {
                IntegrationError::not_found(format!("{} has no tool `{tool}`", manifest.name))
            })?;
        let args = match args {
            Value::Null => Value::Object(Default::default()),
            Value::Object(_) => args,
            _ => {
                return Err(IntegrationError::invalid_input(
                    "tool arguments must be a JSON object",
                ))
            }
        };

        let grants = self.active_grants(id);
        for kind in &spec.requires {
            if !grants.iter().any(|g| g.kind == *kind) {
                return Err(IntegrationError::permission_denied(format!(
                    "{} needs the `{kind}` permission for `{tool}`",
                    manifest.name
                )));
            }
        }

        // Third-party tool metadata is not trusted: at least Medium risk.
        let risk = if third_party {
            spec.risk.max(Risk::Medium)
        } else {
            spec.risk
        };
        let request = ApprovalRequest {
            integration_id: id.to_owned(),
            integration_name: manifest.name.clone(),
            tool: tool.to_owned(),
            tool_description: spec.description.chars().take(500).collect(),
            risk,
            read_only: spec.read_only && !third_party,
            third_party,
            tainted: options.tainted,
            argument_keys: args
                .as_object()
                .map(|o| o.keys().cloned().collect())
                .unwrap_or_default(),
            arguments: preview_arguments(&args),
        };
        let recheck = match self.inner.approver.approve(&request).await {
            ApprovalDecision::Approve => None,
            ApprovalDecision::ApproveChecked(recheck) => Some(recheck),
            ApprovalDecision::Deny(reason) => {
                return Err(IntegrationError::permission_denied(reason));
            }
        };

        let calls = self
            .inner
            .slots
            .read()
            .expect("slots lock")
            .get(id)
            .map(|s| s.calls.clone());
        let _permit = calls
            .ok_or_else(|| IntegrationError::not_found("integration was removed"))?
            .try_acquire_owned()
            .map_err(|_| {
                IntegrationError::unavailable(format!(
                    "{} is busy; try again shortly",
                    manifest.name
                ))
            })?;

        let timeout = spec
            .timeout_ms
            .or(manifest.timeout_ms)
            .map(Duration::from_millis)
            .unwrap_or(self.inner.config.default_timeout)
            .min(self.inner.config.max_timeout);
        let call_token = session.child_token();
        let (ctx, creds) = self.context(id, call_token.clone(), timeout);
        let external = options.cancel.unwrap_or_default();
        // The call runs in a task of its own; a caller that goes away (the
        // user stopped the reply) must stop it too.
        let _stop_with_caller = call_token.clone().drop_guard();

        // The approval was given earlier; the emergency stop or a revoked
        // permission must still take effect before the tool actually starts.
        if let Some(recheck) = &recheck {
            if let Err(reason) = recheck.run() {
                return Err(IntegrationError::permission_denied(reason));
            }
        }

        let task_ctx = ctx.clone();
        let task_tool = tool.to_owned();
        let task =
            tokio::spawn(async move { integration.call_tool(&task_ctx, &task_tool, args).await });
        let abort = task.abort_handle();
        let outcome = tokio::select! {
            joined = task => match joined {
                Ok(r) => r,
                Err(e) if e.is_panic() => Err(IntegrationError::internal("the integration crashed during the call")),
                Err(_) => Err(IntegrationError::cancelled()),
            },
            _ = tokio::time::sleep(timeout) => {
                call_token.cancel();
                abort.abort();
                Err(IntegrationError::timeout(timeout))
            }
            _ = call_token.cancelled() => {
                abort.abort();
                Err(IntegrationError::cancelled())
            }
            _ = external.cancelled() => {
                call_token.cancel();
                abort.abort();
                Err(IntegrationError::cancelled())
            }
        };
        let duration_ms = started.elapsed().as_millis() as u64;
        let notes = ctx.take_notes();
        let keys = request.argument_keys.join(", ");

        match outcome {
            Ok(mut output) => {
                creds.scrub_output(&mut output);
                let truncated = truncate_output(&mut output, self.inner.config.max_output_bytes);
                let outcome = if output.is_error { "toolError" } else { "ok" };
                let detail = format!(
                    "args: [{keys}]{}{}",
                    if notes.is_empty() {
                        String::new()
                    } else {
                        format!("; targets: {}", notes.join(", "))
                    },
                    if truncated { "; output truncated" } else { "" }
                );
                self.audit(
                    id,
                    AuditEvent::ToolCall,
                    Some(tool),
                    outcome,
                    Some(duration_ms),
                    &detail,
                );
                Ok(ToolResult {
                    integration_id: id.to_owned(),
                    tool: tool.to_owned(),
                    output,
                    truncated,
                    duration_ms,
                    untrusted: true,
                })
            }
            Err(mut e) => {
                e.message = creds.scrub(&e.message);
                if !notes.is_empty() {
                    e.message = format!("{} (targets: {})", e.message, notes.join(", "));
                }
                Err(e)
            }
        }
    }
}

/// Truncates text so the serialized output stays under `max` bytes.
fn truncate_output(output: &mut ToolOutput, max: usize) -> bool {
    let mut budget = max;
    let mut truncated = false;
    let mut kept = Vec::with_capacity(output.content.len());
    for item in output.content.drain(..) {
        let text = match item {
            Content::Text { text } => text,
            Content::Json { value } => {
                let size = serde_json::to_string(&value)
                    .map(|s| s.len())
                    .unwrap_or(usize::MAX);
                if size <= budget {
                    budget -= size;
                    kept.push(Content::Json { value });
                    continue;
                }
                serde_json::to_string_pretty(&value).unwrap_or_default()
            }
        };
        if text.len() <= budget {
            budget -= text.len();
            kept.push(Content::Text { text });
        } else {
            truncated = true;
            let mut cut = budget;
            while cut > 0 && !text.is_char_boundary(cut) {
                cut -= 1;
            }
            if cut > 0 {
                kept.push(Content::Text {
                    text: text[..cut].to_owned(),
                });
            }
            budget = 0;
        }
    }
    if truncated {
        kept.push(Content::Text {
            text: format!("[output truncated at {} KiB]", max / 1024),
        });
    }
    output.content = kept;
    truncated
}

struct HostPermissions {
    host: IntegrationHost,
    id: String,
}

impl PermissionView for HostPermissions {
    fn folders(&self, access: FsAccess) -> Vec<PathBuf> {
        let kind = match access {
            FsAccess::Read => PermissionKind::FsRead,
            FsAccess::Write => PermissionKind::FsWrite,
        };
        self.host
            .active_grants(&self.id)
            .into_iter()
            .filter(|g| g.kind == kind)
            .map(|g| PathBuf::from(g.scope))
            .collect()
    }

    fn allows_host(&self, host: &str) -> bool {
        self.host
            .active_grants(&self.id)
            .iter()
            .any(|g| g.kind == PermissionKind::Network && g.scope == host)
    }

    fn allows_process(&self, command: &str) -> bool {
        self.host
            .active_grants(&self.id)
            .iter()
            .any(|g| g.kind == PermissionKind::Process && g.scope == command)
    }
}

/// Credential access for one call. Remembers every secret it handed out so
/// the host can scrub them from results, errors and the activity log.
struct ScopedCredentials {
    host: IntegrationHost,
    id: String,
    slots: Vec<String>,
    exposed: Mutex<Vec<String>>,
}

impl CredentialAccess for ScopedCredentials {
    fn get(&self, slot: &str) -> Result<Option<Secret>, IntegrationError> {
        if !self.slots.iter().any(|s| s == slot) {
            return Err(IntegrationError::permission_denied(format!(
                "credential slot `{slot}` is not declared in the manifest"
            )));
        }
        let granted = self
            .host
            .active_grants(&self.id)
            .iter()
            .any(|g| g.kind == PermissionKind::Credential && g.scope == slot);
        if !granted {
            return Ok(None);
        }
        let secret = self
            .host
            .inner
            .credentials
            .get(&self.id, slot)
            .map_err(IntegrationError::unavailable)?;
        if let Some(s) = &secret {
            if s.expose().len() >= 4 {
                if let Ok(mut e) = self.exposed.lock() {
                    e.push(s.expose().to_owned());
                }
            }
        }
        Ok(secret)
    }
}

impl ScopedCredentials {
    fn scrub(&self, text: &str) -> String {
        let exposed = self.exposed.lock().map(|e| e.clone()).unwrap_or_default();
        exposed.iter().fold(text.to_owned(), |acc, s| {
            acc.replace(s.as_str(), "[redacted]")
        })
    }

    fn scrub_value(&self, v: &mut Value) {
        match v {
            Value::String(s) => *s = self.scrub(s),
            Value::Array(a) => a.iter_mut().for_each(|x| self.scrub_value(x)),
            Value::Object(o) => o.values_mut().for_each(|x| self.scrub_value(x)),
            _ => {}
        }
    }

    fn scrub_output(&self, output: &mut ToolOutput) {
        if self.exposed.lock().map(|e| e.is_empty()).unwrap_or(true) {
            return;
        }
        for c in &mut output.content {
            match c {
                Content::Text { text } => *text = self.scrub(text),
                Content::Json { value } => self.scrub_value(value),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncation_respects_budget_and_char_boundaries() {
        let mut out = ToolOutput {
            content: vec![
                Content::Text {
                    text: "ä".repeat(10),
                },
                Content::Json {
                    value: serde_json::json!({"a": "b".repeat(50)}),
                },
            ],
            is_error: false,
        };
        assert!(truncate_output(&mut out, 25));
        match &out.content[0] {
            Content::Text { text } => assert_eq!(text.len(), 20),
            _ => panic!(),
        }
        assert!(
            matches!(out.content.last(), Some(Content::Text { text }) if text.contains("truncated"))
        );

        let mut small = ToolOutput::text("ok");
        assert!(!truncate_output(&mut small, 100));
        assert_eq!(small, ToolOutput::text("ok"));
    }
}
