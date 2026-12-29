//! Paired extensions may choose a vault, but only desktop approval can grant
//! access to an entry. Only explicitly shared labels leave desktop. Never send paths or raw TOTP seeds.
mod host;
mod pairing;
mod registration;
mod site;
#[cfg(test)]
mod tests;
mod transport;
pub(crate) use host::host_mode;

use crate::{
    AppState,
    vault::browser_access::{Choice, https_origin},
};
use pairing::{Client, Device, MAX_DEVICES, PairError, Pairings};
use registration::Registration;
use serde::{Deserialize, Serialize};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};
use tauri::{AppHandle, Emitter, Manager, Runtime, State};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite};
use tokio::sync::{oneshot, watch};
use tokio::task::JoinSet;
use tokio::time::timeout;
use uuid::Uuid;
use zeroize::Zeroizing;

pub(crate) const PAIRING_MARKER: &str = pairing::STORE_KEY;
const EXTENSION: &str = "chrome-extension://encoakhnddikoppeaccgnnoaoknkbcna/";
const LIFETIME: Duration = Duration::from_secs(60);
type Packet = Zeroizing<Vec<u8>>;

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Action {
    Pair,
    Login,
    Totp,
    Vaults,
    Check,
    Forget,
    Entries,
    Create,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Message<'a> {
    version: u8,
    action: Action,
    token: &'a str,
    client: Option<Client>,
    #[serde(default, borrow)]
    origin: Option<&'a str>,
    #[serde(default, borrow)]
    vault: Option<&'a str>,
    #[serde(default, borrow)]
    entry: Option<&'a str>,
    #[serde(default, borrow)]
    favorite: Option<&'a str>,
    #[serde(default)]
    picker: bool,
    #[serde(default, rename = "fillAfterCreate")]
    fill_after_create: bool,
    #[serde(default)]
    part: Option<LoginPart>,
    #[serde(default, borrow, rename = "fillSession")]
    fill_session: Option<&'a str>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum LoginPart {
    Username,
    Password,
}

struct Request {
    picker: bool,
    entry: Option<String>,
    favorite: Option<String>,
    fill_after_create: bool,
    part: Option<LoginPart>,
    action: Action,
    session: String,
    client: Option<Client>,
    origin: Option<String>,
    vault: Option<String>,
    fill_session: Option<String>,
}

fn parse(bytes: &[u8]) -> Option<Request> {
    let msg: Message<'_> = serde_json::from_slice(bytes).ok()?;
    if msg.version != 1
        || (msg.action != Action::Pair && msg.client.is_some())
        || msg.token.len() != 64
        || !msg
            .token
            .bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
    {
        return None;
    }
    if (msg.fill_after_create && msg.action != Action::Create)
        || msg.fill_session.is_some_and(|session| {
            msg.action != Action::Check
                || session.len() != 64
                || !session
                    .bytes()
                    .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        })
        || (msg.picker
            && (msg.favorite.is_some()
                || msg.entry.is_some()
                || !matches!(msg.action, Action::Login | Action::Totp)))
        || (msg.action == Action::Create && msg.vault.is_none())
        || (msg.part.is_some() && msg.action != Action::Login)
        || (msg.entry.is_some() && msg.favorite.is_some())
        || msg.entry.or(msg.favorite).is_some_and(|id| {
            msg.vault.is_none()
                || !matches!(msg.action, Action::Login | Action::Totp)
                || id.len() != 64
                || !id
                    .bytes()
                    .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        })
    {
        return None;
    }
    if let Some(key) = msg.vault {
        if !matches!(
            msg.action,
            Action::Login | Action::Totp | Action::Entries | Action::Create
        ) || key.len() != 64
            || !key
                .bytes()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        {
            return None;
        }
    }
    match (msg.action, msg.origin) {
        (Action::Pair | Action::Check, None) => (),
        (
            Action::Login
            | Action::Totp
            | Action::Vaults
            | Action::Forget
            | Action::Entries
            | Action::Create,
            Some(site),
        ) if https_origin(site).as_deref() == Some(site) => (),
        _ => return None,
    }
    Some(Request {
        picker: msg.picker,
        entry: msg.entry.map(str::to_owned),
        favorite: msg.favorite.map(str::to_owned),
        part: msg.part,
        fill_after_create: msg.fill_after_create,
        action: msg.action,
        session: crate::sync::sha256_hex(msg.token.as_bytes()),
        client: msg.client,
        origin: msg.origin.map(str::to_owned),
        vault: msg.vault.map(str::to_owned),
        fill_session: msg.fill_session.map(str::to_owned),
    })
}

struct Pending {
    created: Option<(String, Uuid)>,
    id: Uuid,
    request: Request,
    os_epoch: u64,
    deadline: Instant,
    wall_deadline: SystemTime,
    reply: Option<oneshot::Sender<Decision>>,
}

impl Pending {
    fn remaining(&self) -> Option<Duration> {
        let elapsed = self.deadline.checked_duration_since(Instant::now())?;
        let wall = self.wall_deadline.duration_since(SystemTime::now()).ok()?;
        Some(elapsed.min(wall))
    }
}

enum Decision {
    Deny,
    Pair(bool),
    Entries(Vec<String>),
    Created(Uuid),
    Fill(String, bool),
}

// This handle is bound to the exact vault generation, entry and action.
// It is useless after lock/reopen or mutation and never leaves this process.
struct Grant {
    part: Option<LoginPart>,
    id: Uuid,
    session: String,
    origin: String,
    action: Action,
    vault: String,
    entry: keepass::db::EntryId,
    request: Uuid,
    handle: String,
}

#[derive(Default)]
struct Access {
    grants: Vec<Grant>,
    pairings: Pairings,
    pending: Option<Pending>,
    listener: Option<ListenerTask>,
    epoch: u64,
    cleanup: bool,
    repair: bool,
}

pub(crate) struct Browser {
    access: Mutex<Access>,
    invalidation: watch::Sender<Uuid>,
    // Serialize configuration changes without holding the request lock across I/O.
    lifecycle: tokio::sync::Mutex<()>,
}

impl Default for Browser {
    fn default() -> Self {
        Self {
            access: Mutex::default(),
            invalidation: watch::Sender::new(Uuid::new_v4()),
            lifecycle: tokio::sync::Mutex::default(),
        }
    }
}

struct ListenerTask {
    stop: oneshot::Sender<()>,
    task: tauri::async_runtime::JoinHandle<()>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Status {
    enabled: bool,
    paired: usize,
    cleanup: bool,
    repair: bool,
    storage_unavailable: bool,
    devices: Vec<Device>,
    grants: Vec<GrantStatus>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GrantStatus {
    part: Option<LoginPart>,
    id: Uuid,
    device_id: Uuid,
    origin: String,
    vault: String,
    title: String,
    username: String,
    action: Action,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Prompt {
    id: Uuid,
    seconds_left: u64,
    action: Action,
    client: Option<Client>,
    origin: Option<String>,
    choices: Vec<Choice>,
    vault_id: Option<String>,
    part: Option<LoginPart>,
    fill_after_create: bool,
    targeted: bool,
}

impl Browser {
    // Called after the create command releases the registry lock. A stale
    // editor ID alone can never authorize returning a pre-existing password.
    pub(crate) fn note_created(&self, vault: &str, entry: &str) {
        let mut access = self.access();
        if let Some(pending) = access
            .pending
            .as_mut()
            .filter(|p| p.request.action == Action::Create && p.reply.is_some())
        {
            pending.created = Uuid::parse_str(entry).ok().map(|id| (vault.to_owned(), id));
        }
    }

    fn access(&self) -> MutexGuard<'_, Access> {
        self.access.lock().unwrap_or_else(|e| e.into_inner())
    }

    async fn stop(&self) {
        let listener = {
            let mut access = self.access();
            self.invalidate(&mut access);
            access.pairings.devices.clear();
            access.listener.take()
        };
        if let Some(listener) = listener {
            let _ = listener.stop.send(());
            let _ = listener.task.await;
        }
    }

    pub(crate) fn cancel(&self) {
        self.invalidate(&mut self.access());
    }

    pub(crate) fn cancel_for_lock<T>(&self, lock: impl FnOnce() -> T) -> T {
        // Keep new requests behind the lock until the registry is sealed.
        let mut access = self.access();
        self.invalidate(&mut access);
        lock()
    }

    fn invalidate(&self, access: &mut Access) {
        access.pending = None;
        access.grants.clear();
        self.invalidation.send_replace(Uuid::new_v4());
    }

    pub(crate) fn flush_pairings(&self, state: &AppState) {
        self.access().pairings.flush(state.credentials());
    }
}

impl Access {
    fn status(&self, state: &AppState) -> Status {
        let mut devices: Vec<_> = self.pairings.devices.values().cloned().collect();
        devices.sort_by_key(|row| (std::cmp::Reverse(row.last_used), row.id));
        let registry = state.registry();
        let grants = self
            .grants
            .iter()
            .filter_map(|grant| {
                let device = self.pairings.devices.get(&grant.session)?;
                let labels = registry.browser_grant_labels(
                    grant.request,
                    &grant.origin,
                    grant.action,
                    grant.entry,
                    &grant.handle,
                    &grant.vault,
                )?;
                Some(GrantStatus {
                    part: grant.part,
                    id: grant.id,
                    device_id: device.id,
                    origin: grant.origin.clone(),
                    vault: labels.vault,
                    title: labels.title,
                    username: labels.username,
                    action: grant.action,
                })
            })
            .collect();
        Status {
            enabled: self.listener.is_some(),
            paired: devices.len(),
            cleanup: self.cleanup,
            repair: self.repair,
            storage_unavailable: self.pairings.unavailable,
            devices,
            grants,
        }
    }

    fn immediate(&mut self, req: &Request, state: &AppState, marker: &str) -> Option<Packet> {
        if req.action == Action::Pair {
            return None;
        }
        if !self.pairings.devices.contains_key(&req.session) {
            // An unreadable keychain is not a revocation. Keep the profile
            // credential available for a later explicit retry.
            return Some(failure(if self.pairings.unavailable {
                "pairing_storage"
            } else {
                "unpaired"
            }));
        }
        if req.action == Action::Check {
            if req
                .fill_session
                .as_deref()
                .is_some_and(|session| session != marker)
            {
                return Some(failure("stale"));
            }
            return Some(Zeroizing::new(
                serde_json::to_vec(&serde_json::json!({
                    "ok": true,
                    "desktopVersion": env!("CARGO_PKG_VERSION"),
                    "protocol": 1,
                }))
                .unwrap(),
            ));
        }
        self.pairings.used(&req.session, state.credentials());
        let origin = req.origin.as_deref()?;
        let same_site = |g: &Grant| g.session == req.session && g.origin == origin;
        if req.action == Action::Vaults {
            let registry = state.registry();
            let vaults = registry.browser_vaults(origin);
            let entries = self.site_entries(req, &registry);
            return Some(Zeroizing::new(
                serde_json::to_vec(
                    &serde_json::json!({"ok":true,"vaults":vaults,"entries":entries}),
                )
                .unwrap(),
            ));
        }
        if self.pending.is_some() {
            return Some(failure("busy"));
        }
        if req.action == Action::Forget {
            self.grants.retain(|g| !same_site(g));
            return Some(Zeroizing::new(br#"{"ok":true}"#.to_vec()));
        }
        // "All vaults" always opens the picker. Never silently substitute a
        // different vault for a missing or locked one.
        let vault = req.vault.as_deref()?;
        let registry = state.registry();
        if registry.browser_vault_id(origin, vault).is_none() {
            return Some(failure("vault_missing"));
        }
        if req.picker {
            return None;
        }
        // A stored preference only narrows the target. It never replaces a
        // live grant or a desktop approval, even after a lock or database edit.
        if req.favorite.is_some()
            && registry.browser_vault_open(origin, vault)
            && !registry
                .browser_choices(Uuid::new_v4(), origin, req.action, Some(vault))
                .iter()
                .any(|row| req.accepts(row.entry))
        {
            return Some(failure("favorite_missing"));
        }
        let selected = if req.entry.is_some() {
            let Some(entry) = self.selected_entry(req, &registry) else {
                return Some(failure("stale"));
            };
            Some(entry)
        } else {
            None
        };
        let index = self.grants.iter().position(|g| {
            same_site(g)
                && g.vault == vault
                && g.action == req.action
                && g.part == req.part
                && req.action != Action::Entries
                && req.accepts(g.entry)
                && selected.is_none_or(|id| g.entry == id)
        })?;
        let grant = &self.grants[index];
        if let Some(fill) = registry.browser_fill_part(
            grant.request,
            origin,
            req.action,
            &grant.handle,
            Some(vault),
            req.part,
            Some(marker),
        ) {
            return Some(fill.packet);
        }
        self.grants.swap_remove(index);
        None
    }

    fn begin(
        &mut self,
        req: Request,
        os_epoch: u64,
    ) -> Result<(Uuid, oneshot::Receiver<Decision>), &'static str> {
        if self.pending.is_some()
            || (req.action == Action::Pair
                && self.pairings.devices.len() >= MAX_DEVICES
                && !self.pairings.devices.contains_key(&req.session))
        {
            return Err("busy");
        }
        let (reply, rx) = oneshot::channel();
        let id = Uuid::new_v4();
        let lifetime = if req.action == Action::Create {
            Duration::from_secs(180)
        } else {
            LIFETIME
        };
        self.pending = Some(Pending {
            created: None,
            id,
            request: req,
            os_epoch,
            deadline: Instant::now() + lifetime,
            wall_deadline: SystemTime::now() + lifetime,
            reply: Some(reply),
        });
        Ok((id, rx))
    }

    fn respond(
        &mut self,
        id: Uuid,
        choice: Option<String>,
        code: Option<String>,
        remember: bool,
    ) -> Result<(), ()> {
        let pending = self
            .pending
            .as_mut()
            .filter(|p| p.id == id && p.remaining().is_some())
            .ok_or(())?;
        let reply = pending.reply.take().ok_or(())?;
        let decision = match (pending.request.action, choice, code) {
            (_, None, None) => Decision::Deny,
            (Action::Pair, None, Some(code))
                if code.eq_ignore_ascii_case(&pending.request.session[..6]) =>
            {
                Decision::Pair(remember)
            }
            (Action::Entries, Some(ids), None) => {
                Decision::Entries(serde_json::from_str(&ids).map_err(|_| ())?)
            }
            (Action::Create, Some(id), None) => {
                Decision::Created(Uuid::parse_str(&id).map_err(|_| ())?)
            }
            (Action::Login | Action::Totp, Some(id), None) if id.len() == 64 => {
                Decision::Fill(id, remember)
            }
            _ => {
                let _ = reply.send(Decision::Deny);
                return Err(());
            }
        };
        reply.send(decision).map_err(|_| ())
    }

    fn finish(&mut self, id: Uuid, decision: Decision, state: &AppState, marker: &str) -> Packet {
        if !self.pending.as_ref().is_some_and(|p| p.id == id) {
            return failure("denied");
        }
        let pending = self.pending.take().unwrap();
        if state.os_session.check(pending.os_epoch).is_err() {
            return failure("denied");
        }
        if pending.remaining().is_none() {
            return failure("expired");
        }
        let req = &pending.request;
        match decision {
            Decision::Pair(remember) if req.action == Action::Pair => {
                self.grants.retain(|g| g.session != req.session);
                let persistent = match self.pairings.pair(
                    &req.session,
                    req.client,
                    remember,
                    state.credentials(),
                    || {
                        pending.remaining().is_some()
                            && state.os_session.check(pending.os_epoch).is_ok()
                    },
                ) {
                    Ok(persistent) => persistent,
                    Err(PairError::Cancelled) => return failure("denied"),
                    Err(PairError::Storage) => return failure("pairing_storage"),
                };
                if req.client.is_some() {
                    Zeroizing::new(
                        serde_json::to_vec(&serde_json::json!({"ok":true,"persistent":persistent}))
                            .unwrap(),
                    )
                } else {
                    Zeroizing::new(br#"{"ok":true}"#.to_vec())
                }
            }
            Decision::Entries(ids)
                if req.action == Action::Entries
                    && self.pairings.devices.contains_key(&req.session) =>
            {
                let registry = state.registry();
                if pending.remaining().is_none() {
                    return failure("expired");
                }
                self.allow_entries(req, id, &registry, ids)
            }
            Decision::Created(entry)
                if req.action == Action::Create
                    && self.pairings.devices.contains_key(&req.session) =>
            {
                let registry = state.registry();
                if pending.remaining().is_none() {
                    return failure("expired");
                }
                let Some((vault, created)) = pending.created.as_ref() else {
                    return failure("denied");
                };
                if *created != entry
                    || registry
                        .browser_vault_id(
                            req.origin.as_deref().unwrap_or_default(),
                            req.vault.as_deref().unwrap_or_default(),
                        )
                        .as_ref()
                        != Some(vault)
                {
                    return failure("denied");
                }
                Self::created(req, id, &registry, entry, marker)
            }
            Decision::Fill(handle, remember)
                if self.pairings.devices.contains_key(&req.session) =>
            {
                let registry = state.registry();
                if pending.remaining().is_none() {
                    return failure("expired");
                }
                let origin = req.origin.as_deref().unwrap_or_default();
                let Some(fill) = registry.browser_fill_part(
                    id,
                    origin,
                    req.action,
                    &handle,
                    req.vault.as_deref(),
                    req.part,
                    Some(marker),
                ) else {
                    return failure("denied");
                };
                if !req.accepts(fill.entry)
                    || (req.entry.is_some()
                        && self.selected_entry(req, &registry) != Some(fill.entry))
                {
                    return failure("stale");
                }
                // A different account invalidates both permissions for the site.
                self.grants.retain(|g| {
                    g.session != req.session
                        || g.origin != origin
                        || g.action == Action::Entries
                        || (g.vault == fill.vault
                            && g.entry == fill.entry
                            && (g.action != req.action || req.part != g.part))
                });
                if remember {
                    if self.grants.len() >= 256 {
                        self.grants.remove(0);
                    }
                    self.grants.push(Grant {
                        part: req.part,
                        id: Uuid::new_v4(),
                        session: req.session.clone(),
                        origin: origin.to_owned(),
                        action: req.action,
                        vault: fill.vault,
                        entry: fill.entry,
                        request: id,
                        handle,
                    });
                }
                fill.packet
            }
            _ => failure("denied"),
        }
    }
}

fn failure(error: &'static str) -> Packet {
    Zeroizing::new(serde_json::to_vec(&serde_json::json!({"ok":false,"error":error})).unwrap())
}

fn notify<R: Runtime>(app: &AppHandle<R>) {
    let _ = app.emit_to("main", "browser-request", ());
}

struct Connection {
    os_epoch: Option<u64>,
    os_invalidation: watch::Receiver<u64>,
    browser_session: Uuid,
    browser_invalidation: watch::Receiver<Uuid>,
}

impl Connection {
    fn new(state: &AppState) -> Self {
        let (os_epoch, os_invalidation) = state.os_session.subscribe();
        let browser_invalidation = state.browser.invalidation.subscribe();
        let browser_session = *browser_invalidation.borrow();
        Self {
            os_epoch,
            os_invalidation,
            browser_session,
            browser_invalidation,
        }
    }

    fn is_active(&self, state: &AppState) -> bool {
        self.os_epoch
            .is_some_and(|epoch| state.os_session.check(epoch).is_ok())
            && *self.browser_invalidation.borrow() == self.browser_session
    }

    async fn cancelled(&mut self) {
        tokio::select! {
            _ = self.os_invalidation.changed() => {},
            _ = self.browser_invalidation.wait_for(|session| *session != self.browser_session) => {},
        }
    }
}

async fn process<R: Runtime>(
    app: &AppHandle<R>,
    stream: &mut (impl AsyncRead + Unpin),
    epoch: u64,
    connection: &mut Connection,
    request: Request,
) -> Packet {
    let state = app.state::<AppState>();
    let Some(os_epoch) = connection.os_epoch else {
        return failure("denied");
    };
    // Let the extension recognize an already-delivered reply after lock or restart.
    let marker = crate::sync::sha256_hex(
        format!(
            "{}:{os_epoch}:{}",
            connection.browser_session, request.session
        )
        .as_bytes(),
    );
    let pairing = request.action == Action::Pair;
    let lifetime = if request.action == Action::Create {
        Duration::from_secs(180)
    } else {
        LIFETIME
    };
    let (id, decision) = {
        let mut access = state.browser.access();
        if !connection.is_active(&state) {
            return failure("denied");
        }
        if access.listener.is_none() || epoch != access.epoch {
            return failure("disabled");
        }
        if let Some(reply) = access.immediate(&request, &state, &marker) {
            let authenticated = request.action != Action::Check
                && access.pairings.devices.contains_key(&request.session);
            drop(access);
            if authenticated {
                notify(app);
            }
            return reply;
        }
        match access.begin(request, os_epoch) {
            Ok(pair) => pair,
            Err(error) => return failure(error),
        }
    };
    notify(app);
    if connection.is_active(&state)
        && let Some(window) = app.get_webview_window("main")
    {
        // Taking focus closes the browser popup that displays the pairing code.
        if pairing {
            let _ = window.request_user_attention(Some(tauri::UserAttentionType::Informational));
        } else {
            #[cfg(target_os = "macos")]
            let _ = app.show();
            let _ = window.show();
            let _ = window.unminimize();
            if window.set_focus().is_err() {
                let _ =
                    window.request_user_attention(Some(tauri::UserAttentionType::Informational));
            }
        }
    }
    // A disconnected extension must not leave an actionable prompt behind.
    let answer = tokio::select! {
        biased;
        _ = connection.cancelled() => Decision::Deny,
        _ = stream.read_u8() => Decision::Deny,
        result = timeout(lifetime, decision) => result.ok().and_then(Result::ok).unwrap_or(Decision::Deny),
    };
    let reply = state.browser.access().finish(id, answer, &state, &marker);
    notify(app);
    reply
}

fn serve<R: Runtime>(
    app: AppHandle<R>,
    mut stream: impl AsyncRead + AsyncWrite + Unpin,
    epoch: u64,
) -> impl Future<Output = ()> {
    // Capture the session at accept time, including connections queued before
    // the task's first poll and clients still writing the first frame.
    let mut connection = Connection::new(&app.state::<AppState>());
    async move {
        let receive = timeout(
            Duration::from_secs(2),
            host::receive(&mut stream, host::MAX_REQUEST),
        );
        let bytes = tokio::select! {
            biased;
            _ = connection.cancelled() => return,
            result = receive => match result { Ok(Ok(bytes)) => bytes, _ => return },
        };
        let request = parse(&bytes);
        drop(bytes);
        let diagnostic = request
            .as_ref()
            .is_some_and(|r| r.action == Action::Check && r.fill_session.is_none());
        let response = match request {
            Some(request) => process(&app, &mut stream, epoch, &mut connection, request).await,
            None => failure("denied"),
        };
        let time_limit = Duration::from_secs(2);
        if !connection.is_active(&app.state::<AppState>()) {
            let error = if diagnostic {
                "session_changed"
            } else {
                "denied"
            };
            let _ = timeout(time_limit, host::send(&mut stream, &failure(error))).await;
            return;
        }
        // A pipe may accept the frame only partially. On cancellation drop
        // the connection so the native host cannot read a complete old reply.
        tokio::select! {
            biased;
            _ = connection.cancelled() => {},
            _ = timeout(time_limit, host::send(&mut stream, &response)) => {},
        }
    }
}

fn listen<R: Runtime>(
    app: AppHandle<R>,
    mut listener: transport::Listener,
    epoch: u64,
) -> ListenerTask {
    let (stop, shutdown) = oneshot::channel();
    let task = tauri::async_runtime::spawn(async move {
        let mut clients = JoinSet::new();
        let receive = async {
            loop {
                // Reap completed requests and keep at most four clients in flight.
                while clients.try_join_next().is_some() {}
                if clients.len() >= 4 {
                    let _ = clients.join_next().await;
                }
                match listener.accept().await {
                    Ok(stream) => {
                        clients.spawn(serve(app.clone(), stream, epoch));
                    }
                    Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
                }
            }
        };
        tokio::select! {
            biased;
            _ = shutdown => {}
            _ = receive => {}
        }
        drop(listener);
        // Release accepted pipes too, including clients still sending their first frame.
        clients.shutdown().await;
    });
    ListenerTask { stop, task }
}

fn configure_pairings<R: Runtime>(app: &AppHandle<R>, access: &mut Access) {
    if let Ok(directory) = app.path().app_local_data_dir() {
        access.pairings.configure(&directory);
    }
}

async fn start<R: Runtime>(app: &AppHandle<R>, state: &AppState, install: bool) -> Result<(), ()> {
    {
        let mut access = state.browser.access();
        configure_pairings(app, &mut access);
        if access.listener.is_some() {
            access.pairings.restore(state.credentials());
            return Ok(());
        }
    }
    let listener = transport::Listener::bind().await.map_err(|_| ())?;
    if install {
        registration::set(true).map_err(|_| ())?;
    }
    let mut access = state.browser.access();
    access.pairings.restore(state.credentials());
    access.epoch += 1;
    access.listener = Some(listen(app.clone(), listener, access.epoch));
    Ok(())
}

pub(crate) fn restore<R: Runtime>(app: &AppHandle<R>) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let state = app.state::<AppState>();
        let _change = state.browser.lifecycle.lock().await;
        let registration = registration::status();
        if registration == Registration::Ready {
            let _ = start(&app, &state, false).await;
        }
        let mut access = state.browser.access();
        configure_pairings(&app, &mut access);
        access.repair = access.listener.is_none()
            && matches!(registration, Registration::Repair | Registration::Ready);
        access.cleanup = access.listener.is_none() && registration == Registration::Cleanup;
        drop(access);
        notify(&app);
    });
}

#[tauri::command(async)]
pub(crate) fn browser_status(state: State<'_, AppState>) -> Status {
    state.browser.access().status(&state)
}

// Only the explicit retry button may request Keychain interaction. Never hold
// the browser lock or delay OS session sealing while a system prompt is open.
#[tauri::command]
pub(crate) async fn browser_retry_pairings<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, AppState>,
) -> Result<Status, ()> {
    let connection = Connection::new(&state);
    let revision = {
        let access = state.browser.access();
        if access.listener.is_none() || !connection.is_active(&state) {
            return Err(());
        }
        access.pairings.retry_revision()?
    };
    let store = state.credentials.clone();
    let value = tauri::async_runtime::spawn_blocking(move || {
        store.get(
            pairing::STORE_KEY,
            crate::sync::credentials::Interaction::UserInitiated,
        )
    })
    .await
    .map_err(|_| ())?
    .map_err(|_| ())?
    .ok_or(())?;
    let mut access = state.browser.access();
    if access.listener.is_none() || !connection.is_active(&state) {
        return Err(());
    }
    access.pairings.finish_retry(revision, &value)?;
    let status = access.status(&state);
    drop(access);
    notify(&app);
    Ok(status)
}

#[tauri::command]
pub(crate) async fn browser_enable<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<Status, ()> {
    let _change = state.browser.lifecycle.lock().await;
    let result = if enabled {
        start(&app, &state, true).await
    } else {
        state.browser.stop().await;
        let registration = registration::set(false).map_err(|_| ());
        let mut access = state.browser.access();
        configure_pairings(&app, &mut access);
        let pairing = access.pairings.clear(state.credentials());
        registration.and(pairing)
    };
    let mut access = state.browser.access();
    let failed = result.is_err() && access.listener.is_none();
    access.repair = failed && enabled && access.repair;
    access.cleanup =
        failed && !access.repair && (registration::needs_cleanup() || access.pairings.unavailable);
    let status = access.status(&state);
    drop(access);
    notify(&app);
    result.map(|_| status)
}

#[tauri::command(async)]
pub(crate) fn browser_revoke<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, AppState>,
) -> Result<Status, ()> {
    let mut access = state.browser.access();
    state.browser.invalidate(&mut access);
    let result = access.pairings.clear(state.credentials());
    let status = access.status(&state);
    drop(access);
    notify(&app);
    result.map(|_| status)
}

#[tauri::command(async)]
pub(crate) fn browser_revoke_device<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, AppState>,
    id: Uuid,
) -> Result<Status, ()> {
    let mut access = state.browser.access();
    let session = access
        .pairings
        .devices
        .iter()
        .find_map(|(hash, device)| (device.id == id).then(|| hash.clone()));
    let result = if let Some(session) = session {
        if access
            .pending
            .as_ref()
            .is_some_and(|p| p.request.session == session)
        {
            access.pending = None;
        }
        let result = access.pairings.revoke(&session, state.credentials());
        let Access {
            grants, pairings, ..
        } = &mut *access;
        grants.retain(|grant| pairings.devices.contains_key(&grant.session));
        result
    } else {
        Ok(())
    };
    let status = access.status(&state);
    drop(access);
    notify(&app);
    result.map(|_| status)
}

#[tauri::command(async)]
pub(crate) fn browser_revoke_grant<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, AppState>,
    id: Uuid,
) -> Result<Status, ()> {
    let mut access = state.browser.access();
    if let Some(index) = access.grants.iter().position(|grant| grant.id == id) {
        let grant = access.grants.remove(index);
        if access.pending.as_ref().is_some_and(|p| {
            p.request.session == grant.session
                && p.request.origin.as_deref() == Some(&grant.origin)
                && (p.request.action == grant.action || grant.action == Action::Entries)
        }) {
            access.pending = None;
        }
    }
    let status = access.status(&state);
    drop(access);
    notify(&app);
    Ok(status)
}

#[tauri::command(async)]
pub(crate) fn browser_pending(state: State<'_, AppState>) -> Option<Prompt> {
    let access = state.browser.access();
    let pending = access.pending.as_ref()?;
    state.os_session.check(pending.os_epoch).ok()?;
    pending.reply.as_ref()?;
    let request = &pending.request;
    let (choices, vault_id) = if let Some(origin) = &request.origin {
        let registry = state.registry();
        let target = match request.vault.as_deref() {
            Some(key) => Some(registry.browser_vault_id(origin, key)?),
            None => None,
        };
        let mut rows = if request.action == Action::Create {
            vec![]
        } else {
            registry.browser_choices(pending.id, origin, request.action, request.vault.as_deref())
        };
        rows.retain(|row| request.accepts(row.entry));
        if request.entry.is_some() {
            let selected = access.selected_entry(request, &registry);
            rows.retain(|row| Some(row.entry) == selected);
        }
        (rows, target)
    } else {
        (vec![], None)
    };
    let remaining = pending.remaining()?;
    state.os_session.check(pending.os_epoch).ok()?;
    Some(Prompt {
        id: pending.id,
        seconds_left: remaining.as_secs() + 1,
        action: request.action,
        client: request.client,
        origin: request.origin.clone(),
        choices,
        part: request.part,
        fill_after_create: request.fill_after_create,
        targeted: request.favorite.is_some() || request.entry.is_some(),
        vault_id,
    })
}

#[tauri::command(async)]
pub(crate) fn browser_respond(
    state: State<'_, AppState>,
    id: Uuid,
    choice: Option<String>,
    code: Option<String>,
    remember: bool,
) -> Result<(), ()> {
    let mut access = state.browser.access();
    let pending = access.pending.as_ref().ok_or(())?;
    state.os_session.check(pending.os_epoch).map_err(|_| ())?;
    access.respond(id, choice, code, remember)
}
