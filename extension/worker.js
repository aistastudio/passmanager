import { readPairing, savePairing } from "./pairing.js";
import { fillPage } from "./fill.js";

const HOST = "dev.passmanager.browser";
const SESSION_KEY = "browserPairingToken";
const POPUP = chrome.runtime.getURL("popup.html");
const NATIVE_TIMEOUT = 65_000;
const NATIVE_ERRORS = new Set(["denied", "expired", "disabled", "busy", "unavailable", "unpaired", "vault_missing", "pairing_storage", "stale"]);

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
    const timer = setTimeout(() => finish({ ok: false, error: "expired" }), request.action === "create" ? 185_000 : NATIVE_TIMEOUT);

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
        void chrome.runtime.lastError;
        finish({ ok: false, error: "unavailable" });
      });
      port.postMessage(request);
    } catch {
      finish({ ok: false, error: "unavailable" });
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

async function currentVault(key) {
  const value = (await chrome.storage.local.get(key))[key];
  return validVault(value) ? value : "";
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
    .map(({ id, vault, title, username }) => ({ id, vault, title, username })) : [];
  return { vaults, entries, selected: await currentVault(key) };
}

async function fill(operation) {
  const url = secureUrl(operation.url);
  if (!url) return "unsupported";
  if (!await isCurrent(operation)) return "stale";

  const token = await pairedToken();
  if (operation.invalidated) return "stale";
  if (!token) return "unpaired";

  const key = await siteKey(url.origin);
  const saved = await currentVault(key);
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
    return error || "entries_ready";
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
    ...(operation.entry ? { entry: operation.entry } : {}),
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
  if (sender.id !== chrome.runtime.id || sender.url !== POPUP || sender.tab || !message) return;
  if (message.type === "state") {
    void popupState(message.tabId).then(respond, () => respond({ status: "unavailable" }));
    return true;
  }

  const isPair = message.type === "pair";
  const isPage = Number.isInteger(message.tabId) && Number.isInteger(message.windowId) &&
    typeof message.url === "string";
  const vault = message.vault ?? "";
  if (vault !== "" && !validVault(vault)) return;
  if (isPage && (message.type === "vaults" || message.type === "selectVault")) {
    if (pending) {
      respond({ error: "busy" });
      return;
    }
    const change = message.type === "selectVault";
    const operation = { tabId: message.tabId, windowId: message.windowId, url: message.url, vault, status: "waiting" };
    if (change) pending = operation;
    void vaultOptions(operation, change).catch(() => ({ error: "unavailable" })).then(result => {
      if (change) pending = undefined;
      respond(result);
    });
    return true;
  }
  const isFill = isPage && message.type === "fill" && ["login", "totp", "entries", "create"].includes(message.action);
  const { entry, entryVault } = message;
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
  if (change.url !== undefined || change.status === "loading" || change.discarded) invalidate(tabId);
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
