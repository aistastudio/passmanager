const message = (key) => chrome.i18n.getMessage(key);
const connect = document.getElementById("connect");
const account = document.getElementById("account");
const accounts = document.getElementById("account-section");
const entries = document.getElementById("entries");
const reload = document.getElementById("reload");
const create = document.getElementById("create");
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
let expiry;

function clearMetadata() {
  clearTimeout(expiry);
  account.replaceChildren();
  accounts.hidden = true;
  vault.replaceChildren();
  vaultsReady = false;
}

function expireMetadata() {
  clearMetadata();
  vaultError = "list_expired";
  void refresh();
}

document.addEventListener("visibilitychange", () => {
  if (document.hidden && vaultsReady) expireMetadata();
});

void chrome.commands.getAll().then(commands => {
  for (const [button, name] of [[login, "fill-login"], [totp, "fill-totp"]]) {
    const shortcut = commands.find(cmd => cmd.name === name)?.shortcut;
    button.title = shortcut || message("shortcut_unset");
  }
});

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
  const optionsById = new Map(options.map(option => [option.value, option.text]));
  const matches = (result.entries ?? []).filter(item => !selected || item.vault === selected);
  const labels = matches.map(item => [item.username, item.title, !selected && optionsById.get(item.vault)]
    .filter(Boolean).join(" · "));
  const items = matches.map((item, index) => {
    const ambiguous = !(item.username || item.title) || labels.some((label, i) => i !== index && label === labels[index]);
    const option = new Option(ambiguous ? message("ambiguous_entry") : labels[index], item.id);
    option.disabled = ambiguous;
    option.dataset.vault = item.vault;
    return option;
  });
  account.replaceChildren(new Option(message("choose_entry"), ""), ...items);
  // Only preselect the one explicitly shared account for this site.
  if (items.length === 1 && !items[0].disabled) account.selectedIndex = 1;
  accounts.hidden = items.length === 0;
  vaultsReady = true;
  clearTimeout(expiry);
  expiry = setTimeout(expireMetadata, 15_000);
}

async function loadVaults() {
  loadingVaults = true;
  vaultError = "";
  reload.hidden = true;
  show(hint, message("vault_loading"));
  try {
    const result = await chrome.runtime.sendMessage({ type: "vaults", ...page });
    if (result?.error || !result?.vaults) vaultError = result?.error || "unavailable";
    else if (!document.hidden) populate(result);
    else vaultError = "list_expired";
  } catch {
    vaultError = "unavailable";
  } finally {
    loadingVaults = false;
    await refresh();
  }
}

function render(state) {
  if (!state.paired && vaultsReady) clearMetadata();
  document.body.classList.toggle("paired", Boolean(state.paired));
  connect.disabled = Boolean(state.pending) || loadingVaults;
  vaultSection.hidden = !state.paired || !page;
  const busy = sending || state.pending || loadingVaults;
  vault.disabled = forget.disabled = busy || !vaultsReady;
  reload.hidden = !vaultError;
  reload.disabled = busy;
  forget.hidden = !selected;
  const option = vault.selectedOptions[0];
  login.disabled = totp.disabled = vaultSection.hidden || vault.disabled || !option || option.disabled;
  entries.disabled = account.disabled = login.disabled;
  create.disabled = login.disabled || !selected;
  create.title = selected ? "" : message("choose_create");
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
  clearTimeout(expiry);
  account.disabled = entries.disabled = create.disabled = login.disabled = totp.disabled =
    connect.disabled = vault.disabled = forget.disabled = true;
  vaultError = "";
  try {
    const result = await chrome.runtime.sendMessage(request);
    if (request.type === "selectVault") {
      if (result?.error || result?.selected !== request.vault) {
        vault.value = selected;
        vaultError = result?.error || "unavailable";
      } else {
        selected = vault.value = result.selected;
        account.replaceChildren();
        accounts.hidden = true;
      }
    } else {
      clearMetadata();
    }
  } catch {
    vault.value = selected;
    vaultError = "unavailable";
  } finally {
    sending = false;
    if (vaultsReady) expiry = setTimeout(expireMetadata, 15_000);
    await refresh();
  }
}

reload.addEventListener("click", event => {
  if (event.isTrusted && !loadingVaults && !sending) void loadVaults();
});
vault.addEventListener("change", event => void start(event, { type: "selectVault", vault: vault.value, ...page }));
forget.addEventListener("click", event => void start(event, { type: "selectVault", vault: "", ...page }));
connect.addEventListener("click", (event) => void start(event, { type: "pair" }));
for (const [button, action] of [[login, "login"], [totp, "totp"], [entries, "entries"], [create, "create"]]) {
  button.addEventListener("click", (event) => {
    const target = !accounts.hidden && ["login", "totp"].includes(action)
      ? account.value ? { entry: account.value, entryVault: account.selectedOptions[0].dataset.vault } : { picker: true }
      : {};
    if (page) void start(event, { type: "fill", action, vault: selected, ...target, ...page });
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
