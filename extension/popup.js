const message = (key, values) => chrome.i18n.getMessage(key, values);
const get = id => document.getElementById(id);
const account = get("account");
const vault = get("vault");
const connect = get("connect");
const status = get("status");
const diagnose = get("diagnose");
const reload = get("reload");
const shortcuts = {};

document.documentElement.lang = chrome.i18n.getUILanguage();
for (const element of document.querySelectorAll("[data-i18n]")) {
  element.textContent = message(element.dataset.i18n);
}

let page;
let selected = "";
let favorite;
let ready = false;
let sending = false;
let refreshId = 0;
let error = "";
let notice = "";
let expiry;
let lastState = {};
let usePicker = false;

function show(element, value) {
  if (element.textContent !== value) element.textContent = value;
}

function clearMetadata() {
  clearTimeout(expiry);
  account.replaceChildren();
  account.hidden = true;
  vault.replaceChildren();
  ready = false;
  favorite = undefined;
  selected = "";
  get("vault-section").hidden = true;
}

function expireMetadata() {
  clearMetadata();
  error = "list_expired";
  render(lastState);
}

document.addEventListener("visibilitychange", () => {
  if (document.hidden && ready) expireMetadata();
});

void chrome.commands.getAll().then(commands => {
  for (const id of ["login", "totp"]) {
    shortcuts[id] = commands.find(cmd => cmd.name === "fill-" + id)?.shortcut || message("shortcut_unset");
    get(id).title = shortcuts[id];
  }
});

function rowFor(item, source, ambiguous) {
  const row = get("row").content.firstElementChild.cloneNode(true);
  const title = item.title || item.username || message("untitled");
  const label = [title, item.title && item.username, source].filter(Boolean).join(" · ");
  row.querySelector(".title").textContent = title;
  row.querySelector(".username").textContent = item.title ? item.username : "";
  row.querySelector(".source").textContent = ambiguous ? message("ambiguous_entry") : source;
  const starred = !!favorite && favorite === item.favorite;
  row.classList.toggle("starred", starred);
  const target = { entry: item.id, entryVault: item.vault };
  const star = row.querySelector(".star");
  star.hidden = !item.favorite || ambiguous;
  star.title = message(starred ? "unstar" : "star");
  star.setAttribute("aria-label", star.title + " · " + label);
  star.setAttribute("aria-pressed", String(starred));
  star.addEventListener("click", event => start(event, { type: "favorite", ...(starred ? {} : target) }));
  for (const [selector, action] of [[".fill", "login"], [".otp", "totp"]]) {
    const button = row.querySelector(selector);
    if (action === "login") button.textContent = message("fill_short");
    else button.hidden = item.totp === false;
    button.title = message("fill_" + action) + (starred && shortcuts[action] ? " · " + shortcuts[action] : "");
    button.setAttribute("aria-label", button.title + " · " + label);
    button.addEventListener("click", event => start(event, {
      type: "fill", action, ...(ambiguous ? { picker: true } : target),
    }));
  }
  return row;
}

function populate(result) {
  clearMetadata();
  selected = result.selected;
  favorite = result.favorite;
  const names = new Map();
  vault.append(new Option(message("all_vaults"), ""));
  for (const item of result.vaults) {
    const duplicate = result.vaults.some(v => v.id !== item.id && v.name === item.name);
    const label = item.name + (duplicate ? " · " + item.id.slice(0, 6) : "");
    names.set(item.id, label);
    vault.append(new Option(label + (item.locked ? " · " + message("vault_locked") : ""), item.id));
  }
  const missing = selected && !names.has(selected);
  if (missing) {
    const option = new Option(message("vault_missing"), selected);
    option.disabled = true;
    vault.append(option);
  }
  vault.value = selected;
  vault.disabled = !result.vaults.length;
  const locked = result.vaults.length > 0 && (selected
    ? result.vaults.find(v => v.id === selected)?.locked
    : result.vaults.every(v => v.locked));
  const matches = (result.entries ?? []).filter(item => !selected || item.vault === selected);
  const isStar = item => !!favorite && item.favorite === favorite;
  matches.sort((a, b) => Number(isStar(b)) - Number(isStar(a)));
  for (const item of matches) {
    const ambiguous = !(item.username || item.title) || matches.some(other => other !== item &&
      other.vault === item.vault && other.title === item.title && other.username === item.username);
    account.append(rowFor(item, selected ? "" : names.get(item.vault), ambiguous));
  }
  account.hidden = !matches.length;
  const hiddenFavorite = favorite && !matches.some(isStar);
  get("unstar").hidden = !hiddenFavorite;
  get("forget").hidden = !selected && !result.invalidPreference;
  get("picker").hidden = !matches.length && !favorite;
  const unavailable = !!missing || !result.vaults.length || !!result.invalidPreference;
  get("vault-hint").textContent = result.invalidPreference ? message("invalid_choice") :
    missing ? message("vault_missing") : locked ? message("vault_unlock") :
    !result.vaults.length ? message("no_vaults") : "";
  get("empty").textContent = hiddenFavorite ? message("favorite_hidden") :
    matches.length || unavailable || locked ? "" : message("no_shared");
  get("actions").hidden = !!matches.length && !hiddenFavorite;
  usePicker = false;
  get("login").textContent = message(hiddenFavorite ? "favorite_login" : "fill_login");
  get("totp").textContent = message("fill_totp");
  for (const id of ["login", "totp", "entries", "picker"]) get(id).disabled = unavailable;
  get("create").disabled = unavailable || !selected;
  get("create").title = selected ? "" : message("choose_create");
  ready = true;
  expiry = setTimeout(expireMetadata, 15_000);
}

const issues = new Set(["session_changed", "host_error", "desktop_offline", "unavailable", "disabled", "pairing_storage",
  "unpaired", "stale", "favorite_missing", "denied", "expired", "no_form", "update_desktop", "update_extension", "pair_storage_error"]);

function render(state) {
  lastState = state;
  if ((!state.paired || state.pending) && ready) clearMetadata();
  const busy = sending || state.pending;
  get("test-fill").hidden = !state.paired || !!busy || !!error;
  get("versions").hidden = !state.paired || !["connected", "update_extension"].includes(notice) || !!state.pending;
  diagnose.disabled = connect.disabled = reload.disabled = !!busy;
  get("vault-section").hidden = !ready || !state.paired || !page;
  const code = /^[0-9A-F]{6}$/.test(state.pairCode) ? state.pairCode : "";
  show(get("pair-code"), code);
  get("pairing").hidden = !code;
  connect.hidden = !!busy || (state.paired && ready && !notice);
  connect.className = state.paired ? "link" : "primary";
  show(connect, message(state.paired ? "reconnect" : "connect"));
  reload.hidden = !error || !state.paired || !page;
  const key = error || notice || (state.pending ? state.status :
    !page && state.paired ? "unsupported" : state.status);
  const quiet = ready && ["paired", "entries_ready", "pair_saved"].includes(key);
  get("empty").hidden = key === "no_matches" && !favorite;
  get("feedback").hidden = !!quiet || !key;
  status.dataset.warning = String(issues.has(key));
  show(status, quiet ? "" : message(key || "unavailable"));
}

async function refresh() {
  if (sending) return;
  const id = ++refreshId;
  let state;
  try {
    state = await chrome.runtime.sendMessage({ type: "state", tabId: page?.tabId });
  } catch {
    state = { status: "unavailable" };
  }
  if (id !== refreshId || sending) return;
  if (state.pending) {
    error = notice = "";
  }
  if (state.paired && page && !state.pending && !ready && !error && !document.hidden) {
    await send({ type: "vaults", ...page }, state);
    return;
  }
  render(state);
}

async function send(request, state = lastState) {
  sending = true;
  refreshId++;
  const { type } = request;
  // Keep the popup at its current size while updating a preference.
  // The list remains inert and its original privacy timeout still applies.
  const retain = ready && ["favorite", "selectVault", "diagnose"].includes(type);
  if (!retain) clearMetadata();
  get("vault-section").inert = true;
  error = "";
  if (type === "diagnose") notice = "checking";
  else if (type === "vaults") notice = notice || "vault_loading";
  else notice = retain ? "" : type === "pair" ? "pairing" : "waiting";
  render(state);
  try {
    let result = await chrome.runtime.sendMessage(request);
    if (type === "selectVault" && !result?.error) {
      result = result?.selected === request.vault
        ? await chrome.runtime.sendMessage({ type: "vaults", ...page })
        : { error: "stale" };
    }
    if (result?.error) error = result.error;
    else if (type === "diagnose") {
      notice = result.status;
      if (notice === "connected" || result.desktopVersion) {
        const version = result.desktopVersion || message("legacy_version");
        show(get("versions"), message("versions", [chrome.runtime.getManifest().version, version])
          + (notice === "connected" && result.desktopVersion ? " · " + message("compatible") : ""));
        get("versions").hidden = false;
      }
      if (issues.has(notice)) error = notice;
    } else if (type === "vaults" || type === "favorite" || type === "selectVault") {
      if (!result?.vaults) error = "unavailable";
      else if (document.hidden) error = "list_expired";
      else populate(result);
    } else if (result?.status) error = result.status;
  } catch {
    error = "unavailable";
  } finally {
    if (type !== "diagnose" && !(type === "vaults" && notice === "connected")) notice = "";
    if (error || type === "diagnose") clearMetadata();
    get("vault-section").inert = false;
    sending = false;
    await refresh();
  }
}

function start(event, request) {
  if (!event.isTrusted || sending || lastState.pending) return;
  if (request.type === "pair" || request.type === "diagnose") return void send(request);
  if (page && (ready || request.type === "vaults")) void send({ ...page, vault: selected, ...request });
}

get("test-fill").addEventListener("click", event => {
  if (event.isTrusted && !sending && !lastState.pending && lastState.paired) {
    void chrome.tabs.create({ url: chrome.runtime.getURL("test.html") });
  }
});
diagnose.addEventListener("click", event => start(event, { type: "diagnose" }));
connect.addEventListener("click", event => start(event, { type: "pair" }));
reload.addEventListener("click", event => start(event, { type: "vaults" }));
vault.addEventListener("change", event => start(event, { type: "selectVault", vault: vault.value }));
get("forget").addEventListener("click", event => start(event, { type: "selectVault", vault: "" }));
get("unstar").addEventListener("click", event => start(event, { type: "favorite" }));
get("picker").addEventListener("click", () => {
  usePicker = true;
  get("actions").hidden = false;
  get("login").textContent = message("pick_login");
  get("totp").textContent = message("pick_totp");
  get("picker").hidden = true;
  get("login").focus();
});
for (const action of ["login", "totp", "entries", "create"]) {
  get(action).addEventListener("click", event => start(event, {
    type: "fill", action, picker: usePicker && ["login", "totp"].includes(action),
  }));
}

try {
  const [tab] = await chrome.tabs.query({ currentWindow: true, active: true });
  const url = new URL(tab?.url);
  if (url.protocol === "https:" && !url.username && !url.password) {
    page = { tabId: tab.id, windowId: tab.windowId, url: tab.url };
    show(get("site"), url.host);
    get("site").hidden = false;
  }
} catch {
  // Connecting to the desktop app is available on every tab.
}
await refresh();
setInterval(() => void refresh(), 600);
