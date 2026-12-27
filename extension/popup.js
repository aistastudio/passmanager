const message = (key) => chrome.i18n.getMessage(key);
const connect = document.getElementById("connect");
const login = document.getElementById("login");
const totp = document.getElementById("totp");
const pairing = document.getElementById("pairing");
const pairCode = document.getElementById("pair-code");
const status = document.getElementById("status");

document.documentElement.lang = chrome.i18n.getUILanguage();
for (const element of document.querySelectorAll("[data-i18n]")) {
  element.textContent = message(element.dataset.i18n);
}

let page;
let sending = false;
let refreshId = 0;

function show(element, value) {
  if (element.textContent !== value) element.textContent = value;
}

function render(state) {
  document.body.classList.toggle("paired", Boolean(state.paired));
  connect.disabled = Boolean(state.pending);
  login.disabled = totp.disabled = !state.paired || !page || Boolean(state.pending);
  show(connect, message(state.paired ? "reconnect" : "connect"));
  const code = /^[0-9A-F]{6}$/.test(state.pairCode) ? state.pairCode : "";
  show(pairCode, code);
  pairing.hidden = !code;
  const statusKey = state.paired && !page && state.status === "paired" ? "unsupported" : state.status;
  show(status, message(statusKey || "unavailable"));
}

async function refresh() {
  const id = ++refreshId;
  try {
    const state = await chrome.runtime.sendMessage({ type: "state", tabId: page?.tabId });
    if (id === refreshId && !sending) render(state);
  } catch {
    if (id === refreshId && !sending) render({ status: "unavailable" });
  }
}

async function start(event, request) {
  if (!event.isTrusted || sending) return;
  sending = true;
  login.disabled = totp.disabled = connect.disabled = true;
  try {
    await chrome.runtime.sendMessage(request);
  } catch {
    show(status, message("unavailable"));
  } finally {
    sending = false;
    await refresh();
  }
}

connect.addEventListener("click", (event) => void start(event, { type: "pair" }));
for (const [button, action] of [[login, "login"], [totp, "totp"]]) {
  button.addEventListener("click", (event) => {
    if (page) void start(event, { type: "fill", action, ...page });
  });
}

try {
  const [tab] = await chrome.tabs.query({ currentWindow: true, active: true });
  const url = new URL(tab?.url);
  if (url.protocol === "https:" && !url.username && !url.password) {
    page = { tabId: tab.id, windowId: tab.windowId, url: tab.url };
    const site = document.getElementById("site");
    show(site, url.host);
    site.hidden = false;
  }
} catch {
  // Connecting to the desktop app is available on every tab.
}
await refresh();
setInterval(() => void refresh(), 600);
