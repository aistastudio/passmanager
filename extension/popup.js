const message = (key) => chrome.i18n.getMessage(key);
const connect = document.getElementById("connect");
const login = document.getElementById("login");
const totp = document.getElementById("totp");
const pairing = document.getElementById("pairing");
const pairCode = document.getElementById("pair-code");
const vaultSection = document.getElementById("vault-section");
const vault = document.getElementById("vault");
const forget = document.getElementById("forget");
const hint = document.getElementById("vault-hint");
const status = document.getElementById("status");

document.documentElement.lang = chrome.i18n.getUILanguage();
for (const element of document.querySelectorAll("[data-i18n]")) {
  element.textContent = message(element.dataset.i18n);
}

let page;
let sending = false;
let refreshId = 0;
let vaultsReady = false;
let vaultError = "";
let loadingVaults = false;
let selected = "";

function show(element, value) {
  if (element.textContent !== value) element.textContent = value;
}

function populate(result) {
  const options = [new Option(message("all_vaults"), "")];
  selected = result.selected;
  for (const item of result.vaults) {
    const duplicate = result.vaults.some(v => v.id !== item.id && v.name === item.name);
    const label = item.name + (duplicate ? " · " + item.id.slice(0, 6) : "");
    const option = new Option(label + (item.locked ? " · " + message("vault_locked") : ""), item.id);
    option.dataset.locked = String(item.locked);
    options.push(option);
  }
  if (selected && !result.vaults.some(v => v.id === selected)) {
    const missing = new Option(message("vault_missing"), selected);
    missing.disabled = true;
    options.push(missing);
  }
  vault.replaceChildren(...options);
  vault.value = selected;
  vaultsReady = true;
}

async function loadVaults() {
  loadingVaults = true;
  show(hint, message("vault_loading"));
  try {
    const result = await chrome.runtime.sendMessage({ type: "vaults", ...page });
    if (result?.error || !result?.vaults) vaultError = result?.error || "unavailable";
    else populate(result);
  } catch {
    vaultError = "unavailable";
  } finally {
    loadingVaults = false;
    await refresh();
  }
}

function render(state) {
  document.body.classList.toggle("paired", Boolean(state.paired));
  connect.disabled = Boolean(state.pending) || loadingVaults;
  vaultSection.hidden = !state.paired || !page;
  const busy = sending || state.pending || loadingVaults;
  vault.disabled = forget.disabled = busy || !vaultsReady;
  forget.hidden = !selected;
  const option = vault.selectedOptions[0];
  login.disabled = totp.disabled = vaultSection.hidden || vault.disabled || !option || option.disabled;
  if (!vaultSection.hidden && !busy && !vaultsReady && !vaultError) void loadVaults();
  if (vaultsReady) {
    const hintKey = option?.disabled ? "vault_missing" : option?.dataset.locked === "true"
      ? "vault_unlock" : selected ? "vault_selected" : "vault_hint";
    show(hint, message(hintKey));
  } else if (vaultError) show(hint, "");
  show(connect, message(state.paired ? "reconnect" : "connect"));
  const code = /^[0-9A-F]{6}$/.test(state.pairCode) ? state.pairCode : "";
  show(pairCode, code);
  pairing.hidden = !code;
  const statusKey = state.paired && !page && state.status === "paired" ? "unsupported" : state.status;
  show(status, message(vaultError || statusKey || "unavailable"));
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
  login.disabled = totp.disabled = connect.disabled = vault.disabled = forget.disabled = true;
  vaultError = "";
  try {
    const result = await chrome.runtime.sendMessage(request);
    if (request.type === "selectVault") {
      if (result?.error || result?.selected !== request.vault) {
        vault.value = selected;
        vaultError = result?.error || "unavailable";
      } else {
        selected = vault.value = result.selected;
      }
    } else {
      vaultsReady = false;
    }
  } catch {
    vault.value = selected;
    vaultError = "unavailable";
  } finally {
    sending = false;
    await refresh();
  }
}

vault.addEventListener("change", event => void start(event, { type: "selectVault", vault: vault.value, ...page }));
forget.addEventListener("click", event => void start(event, { type: "selectVault", vault: "", ...page }));
connect.addEventListener("click", (event) => void start(event, { type: "pair" }));
for (const [button, action] of [[login, "login"], [totp, "totp"]]) {
  button.addEventListener("click", (event) => {
    if (page) void start(event, { type: "fill", action, vault: selected, ...page });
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
