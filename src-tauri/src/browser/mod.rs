//! Paired extensions may choose a vault, but only desktop approval can grant
//! access to an entry. Never send paths, entry lists or raw TOTP seeds.
mod host;
mod registration;
#[cfg(test)]
mod tests;
mod transport;
pub(crate) use host::host_mode;

use crate::{
    AppState,
    vault::browser_access::{Choice, https_origin},
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};
use tauri::{AppHandle, Emitter, Manager, Runtime, State};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite};
use tokio::sync::oneshot;
use tokio::task::JoinSet;
use tokio::time::timeout;
use uuid::Uuid;
use zeroize::Zeroizing;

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
    Forget,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Message<'a> {
    version: u8,
    action: Action,
    token: &'a str,
    #[serde(default, borrow)]
    origin: Option<&'a str>,
    #[serde(default, borrow)]
    vault: Option<&'a str>,
}

struct Request {
    action: Action,
    session: String,
    origin: Option<String>,
    vault: Option<String>,
}

fn parse(bytes: &[u8]) -> Option<Request> {
    let msg: Message<'_> = serde_json::from_slice(bytes).ok()?;
    if msg.version != 1
        || msg.token.len() != 64
        || !msg
            .token
            .bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
    {
        return None;
    }
    if let Some(key) = msg.vault {
        if !matches!(msg.action, Action::Login | Action::Totp)
            || key.len() != 64
            || !key
                .bytes()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        {
            return None;
        }
    }
    match (msg.action, msg.origin) {
        (Action::Pair, None) => (),
        (Action::Login | Action::Totp | Action::Vaults | Action::Forget, Some(site))
            if https_origin(site).as_deref() == Some(site) =>
        {
            ()
        }
        _ => return None,
    }
    Some(Request {
        action: msg.action,
        session: crate::sync::sha256_hex(msg.token.as_bytes()),
        origin: msg.origin.map(str::to_owned),
        vault: msg.vault.map(str::to_owned),
    })
}

struct Pending {
    id: Uuid,
    request: Request,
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
    Pair,
    Fill(String, bool),
}

// This handle is bound to the exact vault generation, entry and action.
// It is useless after lock/reopen or mutation and never leaves this process.
struct Grant {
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
    sessions: HashSet<String>,
    pending: Option<Pending>,
    listener: Option<ListenerTask>,
    epoch: u64,
    cleanup: bool,
}

#[derive(Default)]
pub(crate) struct Browser {
    access: Mutex<Access>,
    // Serialize configuration changes without holding the request lock across I/O.
    lifecycle: tokio::sync::Mutex<()>,
}

struct ListenerTask {
    stop: oneshot::Sender<()>,
    task: tauri::async_runtime::JoinHandle<()>,
}

#[derive(Serialize)]
pub(crate) struct Status {
    enabled: bool,
    paired: usize,
    cleanup: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Prompt {
    id: Uuid,
    seconds_left: u64,
    action: Action,
    origin: Option<String>,
    choices: Vec<Choice>,
    vault_id: Option<String>,
}

impl Browser {
    fn access(&self) -> MutexGuard<'_, Access> {
        self.access.lock().unwrap_or_else(|e| e.into_inner())
    }

    async fn stop(&self) {
        let listener = {
            let mut access = self.access();
            access.revoke();
            access.listener.take()
        };
        if let Some(listener) = listener {
            let _ = listener.stop.send(());
            let _ = listener.task.await;
        }
    }

    pub(crate) fn cancel(&self) {
        let mut access = self.access();
        access.pending = None;
        access.grants.clear();
    }
}

impl Access {
    fn status(&self) -> Status {
        Status {
            enabled: self.listener.is_some(),
            paired: self.sessions.len(),
            cleanup: self.cleanup,
        }
    }

    fn revoke(&mut self) {
        self.pending = None;
        self.sessions.clear();
        self.grants.clear();
    }

    fn immediate(&mut self, req: &Request, state: &AppState) -> Option<Packet> {
        if req.action == Action::Pair {
            return None;
        }
        if !self.sessions.contains(&req.session) {
            return Some(failure("unpaired"));
        }
        let origin = req.origin.as_deref()?;
        let same_site = |g: &Grant| g.session == req.session && g.origin == origin;
        if req.action == Action::Vaults {
            let vaults = state.registry().browser_vaults(origin);
            return Some(Zeroizing::new(
                serde_json::to_vec(&serde_json::json!({"ok":true,"vaults":vaults})).unwrap(),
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
        let index = self
            .grants
            .iter()
            .position(|g| same_site(g) && g.vault == vault && g.action == req.action)?;
        let grant = &self.grants[index];
        if let Some(fill) = registry.browser_fill(
            grant.request,
            origin,
            req.action,
            &grant.handle,
            Some(vault),
        ) {
            return Some(fill.packet);
        }
        self.grants.swap_remove(index);
        None
    }

    fn begin(&mut self, req: Request) -> Result<(Uuid, oneshot::Receiver<Decision>), &'static str> {
        if self.pending.is_some()
            || (req.action == Action::Pair
                && self.sessions.len() >= 16
                && !self.sessions.contains(&req.session))
        {
            return Err("busy");
        }
        let (reply, rx) = oneshot::channel();
        let id = Uuid::new_v4();
        self.pending = Some(Pending {
            id,
            request: req,
            deadline: Instant::now() + LIFETIME,
            wall_deadline: SystemTime::now() + LIFETIME,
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
                Decision::Pair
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

    fn finish(&mut self, id: Uuid, decision: Decision, state: &AppState) -> Packet {
        if !self.pending.as_ref().is_some_and(|p| p.id == id) {
            return failure("denied");
        }
        let pending = self.pending.take().unwrap();
        if pending.remaining().is_none() {
            return failure("expired");
        }
        let req = &pending.request;
        match decision {
            Decision::Pair if req.action == Action::Pair => {
                self.grants.retain(|g| g.session != req.session);
                self.sessions.insert(req.session.clone());
                Zeroizing::new(br#"{"ok":true}"#.to_vec())
            }
            Decision::Fill(handle, remember) if self.sessions.contains(&req.session) => {
                let registry = state.registry();
                if pending.remaining().is_none() {
                    return failure("expired");
                }
                let origin = req.origin.as_deref().unwrap_or_default();
                let Some(fill) =
                    registry.browser_fill(id, origin, req.action, &handle, req.vault.as_deref())
                else {
                    return failure("denied");
                };
                // A different account invalidates both permissions for the site.
                self.grants.retain(|g| {
                    g.session != req.session
                        || g.origin != origin
                        || (g.vault == fill.vault
                            && g.entry == fill.entry
                            && g.action != req.action)
                });
                if remember {
                    if self.grants.len() >= 256 {
                        self.grants.remove(0);
                    }
                    self.grants.push(Grant {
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

async fn process<R: Runtime>(
    app: &AppHandle<R>,
    stream: &mut (impl AsyncRead + Unpin),
    epoch: u64,
    request: Request,
) -> Packet {
    let state = app.state::<AppState>();
    let pairing = request.action == Action::Pair;
    let (id, decision) = {
        let mut access = state.browser.access();
        if access.listener.is_none() || epoch != access.epoch {
            return failure("disabled");
        }
        if let Some(reply) = access.immediate(&request, &state) {
            return reply;
        }
        match access.begin(request) {
            Ok(pair) => pair,
            Err(error) => return failure(error),
        }
    };
    notify(app);
    if let Some(window) = app.get_webview_window("main") {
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
        _ = stream.read_u8() => Decision::Deny,
        result = timeout(LIFETIME, decision) => result.ok().and_then(Result::ok).unwrap_or(Decision::Deny),
    };
    let reply = state.browser.access().finish(id, answer, &state);
    notify(app);
    reply
}

async fn serve<R: Runtime>(
    app: AppHandle<R>,
    mut stream: impl AsyncRead + AsyncWrite + Unpin,
    epoch: u64,
) {
    let Ok(Ok(bytes)) = timeout(
        Duration::from_secs(2),
        host::receive(&mut stream, host::MAX_REQUEST),
    )
    .await
    else {
        return;
    };
    let request = parse(&bytes);
    drop(bytes);
    let response = match request {
        Some(request) => process(&app, &mut stream, epoch, request).await,
        None => failure("denied"),
    };
    let _ = timeout(Duration::from_secs(2), host::send(&mut stream, &response)).await;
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

async fn start<R: Runtime>(app: &AppHandle<R>, browser: &Browser, install: bool) -> Result<(), ()> {
    if browser.access().listener.is_some() {
        return Ok(());
    }
    let listener = transport::Listener::bind().await.map_err(|_| ())?;
    if install {
        registration::set(true).map_err(|_| ())?;
    }
    let mut access = browser.access();
    access.epoch += 1;
    access.listener = Some(listen(app.clone(), listener, access.epoch));
    Ok(())
}

pub(crate) fn restore<R: Runtime>(app: &AppHandle<R>) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let state = app.state::<AppState>();
        let _change = state.browser.lifecycle.lock().await;
        if registration::registered() {
            let _ = start(&app, &state.browser, false).await;
        }
        let mut access = state.browser.access();
        access.cleanup = access.listener.is_none() && registration::needs_cleanup();
        drop(access);
        notify(&app);
    });
}

#[tauri::command(async)]
pub(crate) fn browser_status(state: State<'_, AppState>) -> Status {
    state.browser.access().status()
}

#[tauri::command]
pub(crate) async fn browser_enable<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<Status, ()> {
    let _change = state.browser.lifecycle.lock().await;
    let result = if enabled {
        start(&app, &state.browser, true).await
    } else {
        state.browser.stop().await;
        registration::set(false).map_err(|_| ())
    };
    let mut access = state.browser.access();
    access.cleanup = result.is_err() && access.listener.is_none() && registration::needs_cleanup();
    let status = access.status();
    drop(access);
    notify(&app);
    result.map(|_| status)
}

#[tauri::command(async)]
pub(crate) fn browser_revoke<R: Runtime>(app: AppHandle<R>, state: State<'_, AppState>) -> Status {
    let mut access = state.browser.access();
    access.revoke();
    let status = access.status();
    drop(access);
    notify(&app);
    status
}

#[tauri::command(async)]
pub(crate) fn browser_pending(state: State<'_, AppState>) -> Option<Prompt> {
    let access = state.browser.access();
    let pending = access.pending.as_ref()?;
    pending.reply.as_ref()?;
    let request = &pending.request;
    let (choices, vault_id) = if let Some(origin) = &request.origin {
        let registry = state.registry();
        let target = match request.vault.as_deref() {
            Some(key) => Some(registry.browser_vault_id(origin, key)?),
            None => None,
        };
        (
            registry.browser_choices(pending.id, origin, request.action, request.vault.as_deref()),
            target,
        )
    } else {
        (vec![], None)
    };
    let remaining = pending.remaining()?;
    Some(Prompt {
        id: pending.id,
        seconds_left: remaining.as_secs() + 1,
        action: request.action,
        origin: request.origin.clone(),
        choices,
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
    state.browser.access().respond(id, choice, code, remember)
}
