import { fillPage } from "./fill.js";

const HOST = "dev.passmanager.browser";
const SESSION_KEY = "browserPairingToken";
const POPUP = chrome.runtime.getURL("popup.html");
const NATIVE_TIMEOUT = 65_000;
const NATIVE_ERRORS = new Set(["denied", "expired", "disabled", "busy", "unavailable", "unpaired"]);

let pending;
let feedback;

async function pairedToken() {
  const token = (await chrome.storage.session.get(SESSION_KEY))[SESSION_KEY];
  return typeof token === "string" && /^[0-9a-f]{64}$/.test(token) ? token : undefined;
}

function nativeRequest(operation, request) {
  return new Promise((resolve) => {
    let port;
    let finished = false;
    const timer = setTimeout(() => finish({ ok: false, error: "expired" }), NATIVE_TIMEOUT);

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
  const error = replyError(await nativeRequest(operation, { version: 1, action: "pair", token }));
  if (error) return error;
  await chrome.storage.session.set({ [SESSION_KEY]: token });
  return "paired";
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

async function fill(operation) {
  const url = secureUrl(operation.url);
  if (!url) return "unsupported";
  if (!await isCurrent(operation)) return "stale";

  const token = await pairedToken();
  if (operation.invalidated) return "stale";
  if (!token) return "unpaired";

  const requestId = crypto.randomUUID();
  let probe;
  try {
    [probe] = await chrome.scripting.executeScript({
      target: { tabId: operation.tabId, frameIds: [0] },
      world: "ISOLATED",
      func: fillPage,
      args: [operation.action, requestId, url.href],
    });
  } catch {
    return operation.invalidated ? "stale" : "no_form";
  }
  if (operation.invalidated || probe?.result === "stale") return "stale";
  if (probe?.frameId !== 0 || !probe.documentId || probe.result !== "ready") return "no_form";

  const reply = await nativeRequest(operation, {
    version: 1,
    origin: url.origin,
    action: operation.action,
    token,
  });
  if (operation.invalidated) return "stale";
  const error = replyError(reply);
  if (error === "unpaired") await chrome.storage.session.remove(SESSION_KEY);
  if (error) return error;

  let credentials;
  if (operation.action === "login" && typeof reply.username === "string" &&
      typeof reply.password === "string" && !/[\r\n]/.test(reply.username) &&
      reply.password && !/[\r\n]/.test(reply.password)) {
    credentials = { username: reply.username, password: reply.password };
  } else if (operation.action === "totp" &&
      typeof reply.code === "string" && /^[0-9]{1,19}$/.test(reply.code)) {
    credentials = { code: reply.code };
  } else {
    return "unavailable";
  }

  if (!await isCurrent(operation)) return "stale";
  try {
    const [result] = await chrome.scripting.executeScript({
      target: { tabId: operation.tabId, documentIds: [probe.documentId] },
      world: "ISOLATED",
      func: fillPage,
      args: [operation.action, requestId, url.href, credentials],
      injectImmediately: true,
    });
    if (result?.frameId === 0 && result.documentId === probe.documentId) {
      if (result.result === "filled" || result.result === "no_form") return result.result;
    }
  } catch {
    // The browser may have discarded the original document during approval.
  }
  return "stale";
}

function setToolbar(tabId, status) {
  const scope = tabId === undefined ? {} : { tabId };
  const badge = status === "waiting" || status === "pairing" ? "…" :
    status === "filled" || status === "paired" ? "OK" : "!";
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
  const paired = Boolean(await pairedToken());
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
  const isFill = message.type === "fill" && ["login", "totp"].includes(message.action) &&
    Number.isInteger(message.tabId) && Number.isInteger(message.windowId) &&
    typeof message.url === "string";
  if (!isPair && !isFill) return;
  if (pending) {
    respond({ status: "busy" });
    return;
  }
  if (isPair) {
    void run({ status: "pairing" }, pair);
  } else {
    const { action, tabId, windowId, url } = message;
    void run({ action, tabId, windowId, url, status: "waiting" }, fill);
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
