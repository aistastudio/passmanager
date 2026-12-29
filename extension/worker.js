import { readPairing, savePairing } from "./pairing.js";
import { fillPage } from "./fill.js";

const HOST = "dev.passmanager.browser";
const SESSION_KEY = "browserPairingToken";
const POPUP = chrome.runtime.getURL("popup.html");
const NATIVE_TIMEOUT = 65_000;
const NATIVE_ERRORS = new Set(["session_changed", "host_error", "desktop_offline", "favorite_missing", "denied", "expired", "disabled", "busy", "unavailable", "unpaired", "vault_missing", "pairing_storage", "stale"]);

let pending;
let feedback;

async function pairedToken() {
  const token = (await chrome.storage.session.get(SESSION_KEY))[SESSION_KEY] ?? await readPairing().catch(() => undefined);
  return typeof token === "string" && /^[0-9a-f]{64}$/.test(token) ? token : undefined;
}

async function dropPairing() {
  await chrome.storage.session.remove(SESSION_KEY);
  await savePairing(null);
}

async function browserName() {
  if (await globalThis.navigator?.brave?.isBrave?.()) return "Brave";
  const agent = globalThis.navigator?.userAgent || "";
  if (agent.includes("Edg/")) return "Edge";
  return agent.includes("Chrome/") ? "Chrome" : "Chromium";
}

function nativeRequest(operation, request) {
  return new Promise((resolve) => {
    let port;
    let finished = false;
    const timer = setTimeout(() => finish({ ok: false, error: "expired" }), request.action === "create" ? 185_000 : ["check", "vaults"].includes(request.action) ? 6000 : NATIVE_TIMEOUT);

    function finish(reply) {
      if (finished) return;
      finished = true;
      clearTimeout(timer);
      operation.cancelNative = undefined;
      try {
        port?.disconnect();
      } finally {
        resolve(reply);
      }
    }

    operation.cancelNative = () => finish(null);
    try {
      port = chrome.runtime.connectNative(HOST);
      port.onMessage.addListener(finish);
      port.onDisconnect.addListener(() => {
        // Chrome exposes the failure only during this callback.
        const failed = Boolean(chrome.runtime.lastError);
        finish({ ok: false, error: failed ? "host_error" : "unavailable" });
      });
      port.postMessage(request);
    } catch {
      finish({ ok: false, error: "host_error" });
    }
  });
}

function replyError(reply) {
  if (reply?.ok === true) return null;
  return NATIVE_ERRORS.has(reply?.error) ? reply.error : "unavailable";
}

function toHex(bytes) {
  return Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");
}

async function pair(operation) {
  const token = await pairedToken() ?? toHex(crypto.getRandomValues(new Uint8Array(32)));
  const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(token));
  operation.code = toHex(new Uint8Array(digest)).slice(0, 6).toUpperCase();
  const reply = await nativeRequest(operation, { version: 1, action: "pair", token, client: await browserName() });
  const error = replyError(reply);
  if (error) return error;
  await chrome.storage.session.set({ [SESSION_KEY]: token });
  try {
    await savePairing(reply.persistent === true ? token : null);
  } catch {
    return "pair_storage_error";
  }
  return reply.persistent === true ? "pair_saved" : "paired";
}

function secureUrl(value) {
  try {
    const url = new URL(value);
    return url.protocol === "https:" && !url.username && !url.password ? url : null;
  } catch {
    return null;
  }
}

async function isCurrent(operation) {
  try {
    const tab = await chrome.tabs.get(operation.tabId);
    return !operation.invalidated && tab.id === operation.tabId && tab.active &&
      tab.windowId === operation.windowId && tab.url === operation.url && !tab.pendingUrl;
  } catch {
    return false;
  }
}

const validVault = (value) => typeof value === "string" && /^[a-f0-9]{64}$/.test(value);

// No raw origins, labels or credentials in the stored site preference.
async function siteKey(origin) {
  const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(origin));
  return "vault:" + toHex(new Uint8Array(digest));
}

async function preference(key) {
  const value = (await chrome.storage.local.get(key))[key];
  // 0.10 stored the vault alone. Write both values atomically when starred.
  if (validVault(value)) return { selected: value };
  if (value === undefined) return { selected: "" };
  if (validVault(value?.vault) && validVault(value?.favorite)) {
    return { selected: value.vault, favorite: value.favorite };
  }
  return { error: "favorite_missing" };
}

async function diagnose(operation) {
  const saved = await pairedToken();
  // Check reachability even before pairing without sending the tab or opening a prompt.
  const token = saved ?? toHex(crypto.getRandomValues(new Uint8Array(32)));
  const reply = await nativeRequest(operation, { version: 1, action: "check", token });
  const error = replyError(reply);
  if (error === "unpaired" && saved) await dropPairing();
  feedback = undefined;
  if (!error) {
    if (!saved) return { status: "not_paired" };
    // 0.11 only acknowledged "check". Do not infer compatibility from a patch number.
    if (reply.protocol === undefined && reply.desktopVersion === undefined) return { status: "connected" };
    const validVersion = typeof reply.desktopVersion === "string" && /^\d{1,5}\.\d{1,5}\.\d{1,5}$/.test(reply.desktopVersion);
    if (!validVersion || !Number.isSafeInteger(reply.protocol) || reply.protocol < 1) return { status: "update_desktop" };
    return { status: reply.protocol === 1 ? "connected" : "update_extension", desktopVersion: reply.desktopVersion };
  }
  return { status: error === "denied" ? "update_desktop" :
    error === "unpaired" && !saved ? "not_paired" : error };
}

async function vaultOptions(operation, change) {
  const url = secureUrl(operation.url);
  if (!url || !await isCurrent(operation)) return { error: "stale" };
  const token = await pairedToken();
  if (!token) return { error: "unpaired" };
  const key = await siteKey(url.origin);
  const request = { version: 1, token, origin: url.origin, action: change ? "forget" : "vaults" };
  const reply = await nativeRequest(operation, request);
  const error = replyError(reply);
  if (error === "unpaired") await dropPairing();
  if (operation.invalidated) return { error: "stale" };
  if (error) return { error };
  if (!await isCurrent(operation)) return { error: "stale" };
  if (change) {
    if (operation.vault) await chrome.storage.local.set({ [key]: operation.vault });
    else await chrome.storage.local.remove(key);
    feedback = undefined;
    return { selected: operation.vault };
  }
  if (!Array.isArray(reply.vaults)) return { error: "unavailable" };
  const vaults = reply.vaults.filter(v => validVault(v?.id) && typeof v.name === "string" &&
    typeof v.locked === "boolean").map(({ id, name, locked }) => ({ id, name, locked }));
  const entries = Array.isArray(reply.entries) ? reply.entries.filter(item => validVault(item?.id) &&
    vaults.some(v => v.id === item.vault && !v.locked) &&
    typeof item.title === "string" && typeof item.username === "string")
    .map(({ id, vault, title, username, favorite, totp }) => ({
      id, vault, title, username,
      ...(validVault(favorite) ? { favorite } : {}),
      ...(typeof totp === "boolean" ? { totp } : {}),
    })) : [];
  const saved = await preference(key);
  if (!await isCurrent(operation)) return { error: "stale" };
  if (operation.type === "favorite") {
    if (saved.error || saved.selected !== operation.vault) return { error: "stale" };
    if (operation.entry) {
      // Only a freshly validated metadata grant can nominate an account.
      const row = entries.find(item => item.id === operation.entry && item.vault === operation.entryVault);
      if (!row?.favorite || (saved.selected && saved.selected !== row.vault)) return { error: "stale" };
      await chrome.storage.local.set({ [key]: { vault: row.vault, favorite: row.favorite } });
      saved.selected = row.vault;
      saved.favorite = row.favorite;
    } else {
      if (!saved.favorite) return { error: "stale" };
      await chrome.storage.local.set({ [key]: saved.selected });
      delete saved.favorite;
    }
    feedback = undefined;
  }
  // Keep the reset control reachable, without implicitly switching to all vaults.
  if (saved.error) return { vaults, entries: [], selected: "", invalidPreference: true };
  return { vaults, entries, ...saved };
}

async function fill(operation) {
  const url = secureUrl(operation.url);
  if (!url) return "unsupported";
  if (!await isCurrent(operation)) return "stale";

  const token = await pairedToken();
  if (operation.invalidated) return "stale";
  if (!token) return "unpaired";

  const key = await siteKey(url.origin);
  const { selected: saved, favorite, error: preferenceError } = await preference(key);
  if (preferenceError) return preferenceError;
  if (operation.invalidated || (!operation.shortcut && saved !== operation.vault)) return "stale";
  const vault = operation.entryVault || saved;
  if (saved && vault !== saved) return "stale";
  const creating = operation.action === "create";
  if (creating && !vault) return "choose_create";
  if (operation.action === "entries") {
    const reply = await nativeRequest(operation, {
      version: 1, token, action: "entries", origin: url.origin, ...(vault ? { vault } : {}),
    });
    if (operation.invalidated) return "stale";
    const error = replyError(reply);
    if (error === "unpaired") await dropPairing();
    return error || (reply.empty === true ? "no_matches" : "entries_ready");
  }
  const action = creating ? "login" : operation.action;
  const requestId = crypto.randomUUID();
  let probe;
  try {
    [probe] = await chrome.scripting.executeScript({
      target: { tabId: operation.tabId, frameIds: [0] },
      world: "ISOLATED",
      func: fillPage,
      args: creating ? [action, requestId, url.href, null, true] : [action, requestId, url.href],
    });
  } catch {
    return operation.invalidated ? "stale" : "no_form";
  }
  if (operation.invalidated || probe?.result === "stale") return "stale";
  if (probe?.frameId !== 0 || !probe.documentId) return "no_form";
  const part = !creating && action === "login" && ["username", "password"].includes(probe.result) ? probe.result : null;
  if (!creating && !part && probe.result !== "ready") return "no_form";
  const fillAfterCreate = creating && probe.result === "ready";

  const reply = await nativeRequest(operation, {
    version: 1,
    origin: url.origin,
    action: operation.action,
    ...(part ? { part } : {}),
    ...(operation.picker ? { picker: true } : {}),
    ...(operation.entry ? { entry: operation.entry } :
      favorite && !operation.picker && !creating ? { favorite } : {}),
    ...(fillAfterCreate ? { fillAfterCreate: true } : {}),
    ...(vault ? { vault } : {}),
    token,
  });
  if (operation.invalidated) return "stale";
  const error = replyError(reply);
  if (error === "unpaired") await dropPairing();
  if (error) return error;

  if (creating && !fillAfterCreate) return reply.created === true ? "created" : "denied";
  if (vault && reply.vault !== vault) return "stale";
  let credentials;
  if (part) {
    if (typeof reply[part] !== "string" || !reply[part] || /[\r\n]/.test(reply[part])) return "unavailable";
    credentials = { [part]: reply[part] };
  } else if (action === "login" && typeof reply.username === "string" &&
      typeof reply.password === "string" && !/[\r\n]/.test(reply.username) &&
      reply.password && !/[\r\n]/.test(reply.password)) {
    credentials = { username: reply.username, password: reply.password };
  } else if (operation.action === "totp" &&
      typeof reply.code === "string" && /^[0-9]{1,19}$/.test(reply.code)) {
    credentials = { code: reply.code };
  } else {
    return "unavailable";
  }

  // The new entry already exists even if the page changed while editing.
  const changed = creating ? "created_unfilled" : "stale";
  if (!await isCurrent(operation)) return changed;
  try {
    // Desktop approval can completely cover the page. Return to the original
    // window without selecting another tab or relaxing the visibility check.
    const browser = await chrome.windows.get(operation.windowId);
    if (!browser.focused) {
      if (browser.state === "minimized" || !await isCurrent(operation)) return changed;
      await chrome.windows.update(operation.windowId, { focused: true });
    }
    if (!await isCurrent(operation)) return changed;
    if (reply.fillSession !== undefined) {
      if (typeof reply.fillSession !== "string" || !/^[0-9a-f]{64}$/.test(reply.fillSession)) return changed;
      const current = await nativeRequest(operation, { version: 1, action: "check", token, fillSession: reply.fillSession });
      if (current?.ok !== true || current.protocol !== 1 || !await isCurrent(operation)) return changed;
    }
    const [result] = await chrome.scripting.executeScript({
      target: { tabId: operation.tabId, documentIds: [probe.documentId] },
      world: "ISOLATED",
      func: fillPage,
      args: [action, requestId, url.href, credentials],
      injectImmediately: true,
    });
    if (result?.frameId === 0 && result.documentId === probe.documentId) {
      if (result.result === "filled") {
        if (!saved && validVault(reply.vault)) {
          await chrome.storage.local.set({ [key]: reply.vault }).catch(() => {});
        }
        return "filled";
      }
      if (result.result === "no_form") return creating ? "created_unfilled" : "no_form";
    }
  } catch {
    // The browser may have discarded the original document during approval.
  }
  return changed;
}

function setToolbar(tabId, status) {
  const scope = tabId === undefined ? {} : { tabId };
  const badge = status === "waiting" || status === "pairing" ? "…" :
    status === "filled" || status === "paired" || status === "pair_saved" || status === "created" || status === "entries_ready" ? "OK" : "!";
  const title = chrome.i18n.getMessage(status);
  void Promise.allSettled([
    chrome.action.setBadgeBackgroundColor({ ...scope, color: "#405673" }),
    chrome.action.setBadgeText({ ...scope, text: badge }),
    chrome.action.setTitle({ ...scope, title: `Passmanager · ${title}` }),
  ]);
}

async function run(operation, task) {
  pending = operation;
  setToolbar(operation.tabId, operation.status);
  let status;
  try {
    status = await task(operation);
  } catch {
    status = "unavailable";
  }
  feedback = { tabId: operation.tabId, status };
  pending = undefined;
  setToolbar(operation.tabId, status);
}

async function popupState(tabId) {
  const active = pending;
  const paired = Boolean(await pairedToken());
  if (active !== pending) return popupState(tabId);
  return {
    paired,
    pending: Boolean(pending),
    pairCode: pending?.code,
    status: pending?.status ??
      (feedback && (feedback.tabId === undefined || feedback.tabId === tabId ||
        (!paired && feedback.status === "unpaired"))
        ? feedback.status : paired ? "paired" : "connect_prompt"),
  };
}

chrome.runtime.onMessage.addListener((message, sender, respond) => {
  if (sender.id !== chrome.runtime.id || !message) return;
  const popup = sender.url === POPUP && !sender.tab;
  // The internal practice tab may check reachability only. It never sees a pairing token,
  // vault list, page URL, account label or the desktop session marker.
  const practice = sender.tab && sender.frameId === 0 && sender.url === chrome.runtime.getURL("test.html")
    && message.type === "diagnose";
  if (!popup && !practice) return;
  if (message.type === "state") {
    void popupState(message.tabId).then(respond, () => respond({ status: "unavailable" }));
    return true;
  }

  const isPair = message.type === "pair";
  const isPage = Number.isInteger(message.tabId) && Number.isInteger(message.windowId) &&
    typeof message.url === "string";
  const vault = message.vault ?? "";
  if (vault !== "" && !validVault(vault)) return;
  if (message.type === "diagnose") {
    if (pending) {
      respond({ status: "busy" });
      return;
    }
    pending = { status: "checking" };
    void diagnose(pending).catch(() => ({ status: "unavailable" })).then(result => {
      pending = undefined;
      respond(result);
    });
    return true;
  }
  if (isPage && ["vaults", "selectVault", "favorite"].includes(message.type)) {
    if (pending) {
      respond({ error: "busy" });
      return;
    }
    const change = message.type === "selectVault";
    const editing = change || message.type === "favorite";
    const { entry, entryVault } = message;
    if (message.type === "favorite" && (entry !== undefined || entryVault !== undefined) &&
        (!validVault(entry) || !validVault(entryVault))) {
      respond({ error: "stale" });
      return;
    }
    const operation = { type: message.type, tabId: message.tabId, windowId: message.windowId,
      url: message.url, vault, status: "waiting", entry, entryVault };
    if (editing) pending = operation;
    void vaultOptions(operation, change).catch(() => ({ error: "unavailable" })).then(result => {
      if (editing) pending = undefined;
      respond(result);
    });
    return true;
  }
  const isFill = isPage && message.type === "fill" && ["login", "totp", "entries", "create"].includes(message.action);
  const { entry, entryVault } = message;
  if (message.picker && (entry || entryVault)) return;
  if ((entry || entryVault) && (!validVault(entry) || !validVault(entryVault) ||
    !["login", "totp"].includes(message.action))) return;
  if (!isPair && !isFill) return;
  if (pending) {
    respond({ status: "busy" });
    return;
  }
  if (isPair) {
    void run({ status: "pairing" }, pair);
  } else {
    const { action, tabId, windowId, url } = message;
    void run({ action, tabId, windowId, url, vault, entry, entryVault, picker: message.picker === true, status: "waiting" }, fill);
  }
  respond({ accepted: true });
});

function invalidate(tabId) {
  if (!pending || pending.tabId === undefined || pending.tabId !== tabId) return;
  pending.invalidated = true;
  pending.cancelNative?.();
}

chrome.tabs.onUpdated.addListener((tabId, change) => {
  if (change.url !== undefined || change.status === "loading" || change.discarded) {
    if (feedback?.tabId === tabId) feedback = undefined;
    invalidate(tabId);
  }
});
chrome.tabs.onActivated.addListener(({ tabId, windowId }) => {
  if (pending && pending.windowId === windowId && pending.tabId !== tabId) invalidate(pending.tabId);
});
chrome.tabs.onRemoved.addListener(invalidate);
chrome.tabs.onDetached.addListener(invalidate);
chrome.tabs.onReplaced.addListener((_added, removed) => invalidate(removed));

// A browser command is an activeTab user gesture, like opening the popup.
chrome.commands?.onCommand.addListener((command, tab) => {
  const action = command === "fill-login" ? "login" : command === "fill-totp" ? "totp" : null;
  if (!action || pending || !Number.isInteger(tab?.id) || !Number.isInteger(tab.windowId)) return;
  if (!secureUrl(tab.url)) {
    setToolbar(tab.id, "unsupported");
    return;
  }
  void run({ action, shortcut: true, tabId: tab.id, windowId: tab.windowId, url: tab.url, status: "waiting" }, fill);
});
