import "./check-browser-forms.mjs";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFile } from "node:fs/promises";
import { setImmediate } from "node:timers/promises";
import { test } from "node:test";
import { JSDOM } from "jsdom";
import { fillPage } from "../extension/fill.js";

const extensionId = "encoakhnddikoppeaccgnnoaoknkbcna";
const popupUrl = `chrome-extension://${extensionId}/popup.html`;
const pageUrl = "https://example.test:8443/login?return=private#form";
const fakeLogin = { username: "test@example.test", password: "example test password" };
const sessionKey = "browserPairingToken";
const sessionToken = "a".repeat(64);

test("the manifest pins the host's public extension ID and requests only scoped permissions", async () => {
  const manifest = JSON.parse(await readFile(new URL("../extension/manifest.json", import.meta.url)));
  const id = createHash("sha256").update(Buffer.from(manifest.key, "base64"))
    .digest("hex").slice(0, 32).replace(/./g, (digit) => String.fromCharCode(97 + parseInt(digit, 16)));
  assert.equal(id, extensionId);
  const native = await readFile(new URL("../src-tauri/src/browser/mod.rs", import.meta.url), "utf8");
  assert.ok(native.includes(`"chrome-extension://${id}/"`));
  assert.equal(manifest.version, JSON.parse(await readFile(new URL("../package.json", import.meta.url))).version);
  assert.equal(manifest.manifest_version, 3);
  assert.deepEqual(manifest.permissions, ["activeTab", "scripting", "nativeMessaging", "storage"]);
  for (const key of ["host_permissions", "content_scripts", "externally_connectable", "web_accessible_resources"]) {
    assert.equal(manifest[key], undefined);
  }
  const catalogs = await Promise.all(["en", "ru"].map(async (lang) => JSON.parse(
    await readFile(new URL(`../extension/_locales/${lang}/messages.json`, import.meta.url)),
  )));
  assert.deepEqual(Object.keys(catalogs[0]).sort(), Object.keys(catalogs[1]).sort());
});

function event() {
  const listeners = [];
  return {
    addListener(listener) { listeners.push(listener); },
    emit(...args) { for (const listener of listeners) listener(...args); },
  };
}

let workerVersion = 0;
async function worker({ paired = true } = {}) {
  const requests = [];
  const injections = [];
  const badges = [];
  const local = {};
  const session = paired ? { [sessionKey]: sessionToken } : {};
  const tab = { id: 8, windowId: 3, active: true, url: pageUrl };
  const onMessage = event();
  const chrome = {
    runtime: {
      id: extensionId,
      getURL: () => popupUrl,
      onMessage,
      connectNative(name) {
        assert.equal(name, "dev.passmanager.browser");
        const port = {
          onMessage: event(),
          onDisconnect: event(),
          disconnected: false,
          postMessage(request) { requests.push({ request, port }); },
          disconnect() { port.disconnected = true; },
        };
        return port;
      },
    },
    i18n: { getMessage: (id) => id },
    action: {
      setBadgeBackgroundColor: async () => {},
      setBadgeText: async () => {},
      setTitle: async ({ title }) => { badges.push(title); },
    },
    storage: {
      local: {
        get: async () => ({ ...local }),
        set: async items => Object.assign(local, items),
        remove: async key => { delete local[key]; },
      },
      session: {
        get: async () => ({ ...session }),
        set: async (items) => Object.assign(session, items),
        remove: async (key) => { delete session[key]; },
      },
    },
    windows: {
      get: async () => ({ focused: true }),
      update: async () => assert.fail("Already focused"),
    },
    commands: { onCommand: event() },
    tabs: {
      get: async () => ({ ...tab }),
      onUpdated: event(),
      onActivated: event(),
      onRemoved: event(),
      onDetached: event(),
      onReplaced: event(),
    },
    scripting: {
      async executeScript(injection) {
        injections.push(injection);
        const result = injection.args.length === 3 ? "ready" : "filled";
        return [{ documentId: "original-document", frameId: 0, result }];
      },
    },
  };
  globalThis.chrome = chrome;
  await import(`../extension/worker.js?test=${++workerVersion}`);
  const sender = { id: extensionId, url: popupUrl };
  const send = (payload) => new Promise((resolve) => onMessage.emit(payload, sender, resolve));
  const state = () => send({ type: "state", tabId: tab.id });
  const fill = (action = "login", vault = "") => send({
    type: "fill", action, vault, tabId: tab.id, windowId: tab.windowId, url: pageUrl,
  });
  return { chrome, requests, injections, badges, session, local, tab, sender, send, state, fill };
}

async function until(get, predicate = Boolean) {
  const deadline = Date.now() + 1500;
  while (Date.now() < deadline) {
    const value = await get();
    if (predicate(value)) return value;
    await setImmediate();
  }
  assert.fail("Worker did not reach the expected state");
}

test("pairing keeps its display code across popup requests and stores only an approved session token", async () => {
  const app = await worker({ paired: false });
  assert.deepEqual(await app.send({ type: "pair" }), { accepted: true });
  const { port, request } = await until(() => app.requests[0]);
  assert.deepEqual(Object.keys(request).sort(), ["action", "client", "token", "version"]);
  assert.equal(request.action, "pair");
  assert.match(request.token, /^[0-9a-f]{64}$/);
  const code = createHash("sha256").update(request.token).digest("hex").slice(0, 6).toUpperCase();
  const state = await app.state();
  assert.equal(state.pairCode, code);
  assert.equal(JSON.stringify(state).includes(request.token), false);
  app.chrome.tabs.onRemoved.emit(app.tab.id);
  assert.equal(port.disconnected, false);
  assert.deepEqual(await app.state(), state);
  assert.deepEqual(app.session, {});
  assert.deepEqual(await app.fill(), { status: "busy" });
  port.onMessage.emit({ ok: true });
  const pairedState = await until(app.state, (current) => !current.pending);
  assert.equal(pairedState.paired, true);
  assert.equal(pairedState.pairCode, undefined);
  assert.deepEqual(app.session, { [sessionKey]: request.token });
  assert.equal(port.disconnected, true);
});

test("reconnecting reuses the current browser session capability", async () => {
  const app = await worker();
  assert.deepEqual(await app.send({ type: "pair" }), { accepted: true });
  const { port, request } = await until(() => app.requests[0]);
  assert.deepEqual(request, { version: 1, action: "pair", client: "Chromium", token: sessionToken });
  port.onMessage.emit({ ok: true });
  assert.equal((await until(app.state, (state) => !state.pending)).status, "paired");
  assert.deepEqual(app.session, { [sessionKey]: sessionToken });
});

test("login sends only the origin and binds the eventual fill to the probed top document", async () => {
  const app = await worker();
  assert.deepEqual(await app.fill(), { accepted: true });
  const { port, request } = await until(() => app.requests[0]);
  assert.deepEqual(request, { version: 1, action: "login", origin: "https://example.test:8443", token: sessionToken });
  assert.deepEqual(app.injections[0].target, { tabId: 8, frameIds: [0] });
  assert.equal(app.injections[0].world, "ISOLATED");
  assert.equal(app.injections[0].args.length, 3);
  port.onMessage.emit({ ok: true, ...fakeLogin });
  const state = await until(app.state, (current) => !current.pending);
  assert.equal(state.status, "filled");
  assert.equal(JSON.stringify(state).includes(fakeLogin.password), false);
  assert.equal(JSON.stringify(app.badges).includes(fakeLogin.password), false);
  assert.deepEqual(app.injections[1].target, { tabId: 8, documentIds: ["original-document"] });
  assert.deepEqual(app.injections[1].args[3], fakeLogin);
  assert.equal(port.disconnected, true);
});

test("TOTP sends a distinct request and preserves leading zeroes", async () => {
  const app = await worker();
  await app.fill("totp");
  const { port, request } = await until(() => app.requests[0]);
  assert.equal(request.action, "totp");
  port.onMessage.emit({ ok: true, code: "031415", password: fakeLogin.password });
  assert.equal((await until(app.state, (current) => !current.pending)).status, "filled");
  assert.deepEqual(app.injections[1].args[3], { code: "031415" });
});

test("navigation and tab switches cancel even when the user returns before approval", async () => {
  for (const tabEvent of [
    ({ chrome, tab }) => chrome.tabs.onUpdated.emit(tab.id, { url: "https://example.test:8443/other" }),
    ({ chrome, tab }) => chrome.tabs.onUpdated.emit(tab.id, { status: "loading" }),
    ({ chrome, tab }) => chrome.tabs.onActivated.emit({ windowId: tab.windowId, tabId: 9 }),
    ({ tab }) => { tab.active = false; },
  ]) {
    const app = await worker();
    await app.fill();
    const { port } = await until(() => app.requests[0]);
    tabEvent(app);
    port.onMessage.emit({ ok: true, ...fakeLogin });
    assert.equal((await until(app.state, (state) => !state.pending)).status, "stale");
    assert.equal(app.injections.length, 1);
  }
});

test("tab invalidation disconnects the host immediately and allows another request without a reply", async () => {
  const app = await worker();
  await app.fill();
  const { port } = await until(() => app.requests[0]);
  app.chrome.tabs.onRemoved.emit(app.tab.id);

  assert.equal(port.disconnected, true);
  assert.equal((await until(app.state, (state) => !state.pending)).status, "stale");
  assert.equal(app.injections.length, 1);
  assert.equal(app.session[sessionKey], sessionToken);

  app.tab.id = 9;
  assert.deepEqual(await app.fill(), { accepted: true });
  const next = await until(() => app.requests[1]);
  port.onMessage.emit({ ok: true, ...fakeLogin });
  assert.equal((await app.state()).pending, true);
  assert.equal(app.injections.length, 2);
  next.port.onMessage.emit({ ok: true, ...fakeLogin });
  assert.equal((await until(app.state, (state) => !state.pending)).status, "filled");
  assert.deepEqual(app.injections[2].target, { tabId: 9, documentIds: ["original-document"] });
});

test("stale pairing is cleared and malformed, denied, or cut-off native replies stay out of tabs", async () => {
  for (const [reply, expected] of [
    [{ ok: false, error: "unpaired" }, "unpaired"],
    [{ ok: false, error: "denied" }, "denied"],
    [{ ok: true, username: fakeLogin.username }, "unavailable"],
    [undefined, "unavailable"],
  ]) {
    const app = await worker();
    await app.fill();
    const { port } = await until(() => app.requests[0]);
    if (reply) port.onMessage.emit(reply);
    else port.onDisconnect.emit();
    const state = await until(app.state, (current) => !current.pending);
    assert.equal(state.status, expected);
    assert.equal(state.paired, expected !== "unpaired");
    if (expected === "unpaired") {
      assert.equal((await app.send({ type: "state", tabId: 9 })).status, "unpaired");
    }
    assert.equal(app.injections.length, 1);
  }
});

test("the worker ignores fill messages from content scripts and other popup URLs", async () => {
  const app = await worker();
  const payload = { type: "fill", action: "login", tabId: app.tab.id, windowId: app.tab.windowId, url: pageUrl };
  const respond = () => assert.fail("An unauthorized sender received a response");
  app.chrome.runtime.onMessage.emit(payload, { ...app.sender, tab: app.tab, url: pageUrl }, respond);
  app.chrome.runtime.onMessage.emit(payload, { ...app.sender, url: `${popupUrl}?other` }, respond);
  await setImmediate();
  assert.deepEqual(app.injections, []);
  assert.deepEqual(app.requests, []);
});

const loginForm = `
  <form action="/session" method="post">
    <label>Username <input id="user" autocomplete="username"></label>
    <label>Password <input id="password" type="password" autocomplete="current-password"></label>
    <button>Sign in</button>
  </form>`;

function page(html, url = pageUrl) {
  const dom = new JSDOM(html, { url, pretendToBeVisual: true, runScripts: "outside-only" });
  const { window } = dom;
  const { document } = window;
  window.setTimeout = () => 0;
  window.HTMLElement.prototype.checkVisibility = function () {
    for (let element = this; element; element = element.parentElement) {
      const style = window.getComputedStyle(element);
      if (style.opacity === "0" || style.visibility === "hidden" || style.display === "none") return false;
    }
    return true;
  };
  window.HTMLElement.prototype.getBoundingClientRect = function () {
    const index = Array.from(document.querySelectorAll("input")).indexOf(this);
    return { left: 10, right: 210, top: index * 40, bottom: index * 40 + 25 };
  };
  document.elementFromPoint = (_x, y) => document.querySelectorAll("input")[Math.floor(y / 40)];
  const inject = window.eval(`(${fillPage.toString()})`);
  return {
    dom, document,
    probe: (action = "login") => inject(action, "request-id", url),
    fill: (credentials = fakeLogin, action = "login") => inject(action, "request-id", url, credentials),
  };
}

test("a login fills the unchanged form with input events and never submits it", () => {
  const site = page(loginForm);
  const form = site.document.querySelector("form");
  let inputEvents = 0;
  form.addEventListener("input", () => inputEvents++);
  form.addEventListener("submit", () => assert.fail("The extension submitted the form"));
  assert.equal(site.probe(), "ready");
  assert.equal(site.fill(), "filled");
  assert.equal(site.document.getElementById("user").value, fakeLogin.username);
  assert.equal(site.document.getElementById("password").value, fakeLogin.password);
  assert.equal(inputEvents, 2);
  assert.equal(site.fill(), "stale");
  site.dom.window.close();
});

test("TOTP requires a single full-size explicit code field", () => {
  const site = page('<form method="post"><input id="otp" type="text" autocomplete="one-time-code" maxlength="6"></form>');
  assert.equal(site.probe("totp"), "ready");
  assert.equal(site.fill({ code: "031415" }, "totp"), "filled");
  assert.equal(site.document.getElementById("otp").value, "031415");
  site.dom.window.close();
  const split = page('<form method="post"><input autocomplete="one-time-code" maxlength="1"><input maxlength="1"></form>');
  assert.equal(split.probe("totp"), "no_form");
  assert.equal(split.fill({ code: "031415" }, "totp"), "stale");
  assert.equal(split.document.querySelector("input").value, "");
  split.dom.window.close();
});

test("unsafe, hidden, ambiguous and registration targets fail inspection", () => {
  const cases = [
    loginForm.replace('action="/session"', 'action="https://other.example.test/session"'),
    loginForm.replace('action="/session"', 'action="http://example.test:8443/session"'),
    loginForm.replace('action="/session"', 'action="blob:https://example.test:8443/object"'),
    loginForm.replace('action="/session"', 'action="   "'),
    loginForm.replace("<button>", '<button formaction="//other.example.test/session">'),
    loginForm.replace("<button>", '<button formaction="blob:https://example.test:8443/object">'),
    loginForm.replace("<button>", '<button formaction="   ">'),
    loginForm.replace(' method="post"', ""),
    loginForm.replace('method="post"', 'method="get"'),
    loginForm.replace('method="post"', 'method="put"'),
    loginForm.replace("<button>", '<button formmethod="get">'),
    loginForm.replace("<button>", '<button formmethod="">'),
    '<base href="https://other.example.test/">' + loginForm,
    loginForm.replace('<input id="password"', '<input hidden id="password"'),
    loginForm.replace('<input id="password"', '<input readonly id="password"'),
    loginForm.replace('<label>Password', '<label style="opacity: 0">Password'),
    loginForm.replace('type="password"', 'type="password" value="existing"'),
    loginForm.replace("</form>", '<input autocomplete="username"></form>'),
    loginForm.replace("</form>", '<input type="password"></form>'),
    loginForm.replace("current-password", "new-password"),
    loginForm.replace("Sign in", "Create an account"),
    loginForm.replace("Sign in", "Зарегистрироваться"),
  ];
  for (const html of cases) {
    const site = page(html);
    assert.equal(site.probe(), "no_form", html);
    site.dom.window.close();
  }
  const otp = page('<form method="post"><input autocomplete="one-time-code"><button formmethod="get">Verify</button></form>');
  assert.equal(otp.probe("totp"), "no_form");
  otp.dom.window.close();
});

test("absent and empty actions use the current document URL with a cross-origin base", () => {
  for (const action of ["", 'action=""']) {
    const form = loginForm
      .replace('action="/session"', action)
      .replace("<button>", '<button formaction="">');
    const site = page('<base href="https://other.example.test/">' + form);
    assert.equal(site.probe(), "ready");
    assert.equal(site.fill(), "filled");
    site.dom.window.close();
  }
  const whitespace = loginForm
    .replace('action="/session"', 'action=""')
    .replace("<button>", '<button formaction="   ">');
  const site = page('<base href="https://other.example.test/">' + whitespace);
  assert.equal(site.probe(), "no_form");
  site.dom.window.close();
});

test("replacement, action mutation, and same-document URL changes prevent delivery", () => {
  for (const mutate of [
    ({ document }) => { document.querySelector("form").outerHTML = loginForm; },
    ({ document }) => { document.querySelector("form").action = "/another"; },
    ({ document }) => { document.querySelector("button").setAttribute("formaction", "/another"); },
    ({ document }) => { document.querySelector("button").setAttribute("formmethod", "get"); },
    ({ dom }) => { dom.window.history.pushState(null, "", "/other"); },
  ]) {
    const site = page(loginForm);
    assert.equal(site.probe(), "ready");
    mutate(site);
    assert.equal(site.fill(), "stale");
    assert.equal(site.document.getElementById("password").value, "");
    site.dom.window.close();
  }
});

test("first successful fill remembers only the scoped vault and rejects a different reply", async () => {
  const app = await worker();
  const vault = "c".repeat(64);
  const key = "vault:" + createHash("sha256").update(new URL(pageUrl).origin).digest("hex");
  await app.fill();
  const first = await until(() => app.requests[0]);
  assert.deepEqual(app.local, {});
  first.port.onMessage.emit({ ok: true, ...fakeLogin, vault });
  assert.equal((await until(app.state, state => !state.pending)).status, "filled");
  assert.deepEqual(app.local, { [key]: vault });
  assert.deepEqual(app.session, { [sessionKey]: sessionToken });
  await app.fill("totp");
  assert.equal((await until(app.state, state => !state.pending)).status, "stale");
  assert.equal(app.requests.length, 1);
  await app.fill("totp", vault);
  const second = await until(() => app.requests[1]);
  assert.equal(second.request.vault, vault);
  second.port.onMessage.emit({ ok: true, code: "031415", vault: "d".repeat(64) });
  assert.equal((await until(app.state, state => !state.pending)).status, "stale");
  assert.equal(app.injections.length, 3);
  assert.deepEqual(app.local, { [key]: vault });
});

test("picker strips extra metadata and revokes before switching or forgetting a site", async () => {
  const app = await worker();
  const page = { tabId: app.tab.id, windowId: app.tab.windowId, url: pageUrl };
  const vault = { id: "b".repeat(64), name: "Work", locked: true };
  const options = app.send({ type: "vaults", ...page });
  const first = await until(() => app.requests[0]);
  assert.deepEqual(first.request, { version: 1, action: "vaults", origin: new URL(pageUrl).origin, token: sessionToken });
  first.port.onMessage.emit({ ok: true, vaults: [{ ...vault, ...fakeLogin }, { id: "invalid" }] });
  assert.deepEqual(await options, { selected: "", vaults: [vault], entries: [] });
  const select = id => app.send({ type: "selectVault", vault: id, ...page });
  const choice = select(vault.id);
  const change = await until(() => app.requests[1]);
  assert.equal(change.request.action, "forget");
  assert.deepEqual(app.local, {});
  change.port.onMessage.emit({ ok: true });
  assert.deepEqual(await choice, { selected: vault.id });
  assert.deepEqual(Object.values(app.local), [vault.id]);
  const denied = select("");
  (await until(() => app.requests[2])).port.onMessage.emit({ ok: false, error: "busy" });
  assert.deepEqual(await denied, { error: "busy" });
  assert.deepEqual(Object.values(app.local), [vault.id]);
  const reset = select("");
  const removal = await until(() => app.requests[3]);
  assert.equal(removal.request.action, "forget");
  removal.port.onMessage.emit({ ok: true });
  assert.deepEqual(await reset, { selected: "" });
  assert.deepEqual(app.local, {});
  assert.deepEqual(app.injections, []);
});

test("returning from desktop approval focuses only the original window and rechecks the tab", async () => {
  for (const changed of [false, true]) {
    const app = await worker();
    let focused = false;
    app.chrome.windows.get = async () => ({ focused: false });
    app.chrome.windows.update = async (id, options) => {
      assert.equal(id, app.tab.windowId);
      assert.deepEqual(options, { focused: true });
      focused = true;
      if (changed) app.tab.active = false;
    };
    await app.fill();
    (await until(() => app.requests[0])).port.onMessage.emit({ ok: true, ...fakeLogin });
    assert.equal((await until(app.state, state => !state.pending)).status, changed ? "stale" : "filled");
    assert.equal(focused, true);
    assert.equal(app.injections.length, changed ? 1 : 2);
  }
});

test("a fill from a prior desktop session is rejected before page injection", async () => {
  for (const valid of [true, false]) {
    const app = await worker();
    const fillSession = "b".repeat(64);
    await app.fill();
    (await until(() => app.requests[0])).port.onMessage.emit({ ok: true, ...fakeLogin, fillSession });
    const { port, request } = await until(() => app.requests[1]);
    assert.deepEqual(request, { version: 1, action: "check", token: sessionToken, fillSession });
    assert.equal(app.injections.length, 1);
    assert.equal((await app.state()).pending, true);
    port.onMessage.emit(valid ? { ok: true, protocol: 1 } : { ok: false, error: "stale" });
    const state = await until(app.state, current => !current.pending);
    assert.equal(state.status, valid ? "filled" : "stale");
    assert.equal(JSON.stringify(state).includes(fillSession), false);
    assert.equal(app.injections.length, valid ? 2 : 1);
    if (valid) assert.deepEqual(app.injections[1].args[3], fakeLogin);
  }
});

test("keyboard commands probe the active tab and request only the visible login step", async () => {
  for (const part of ["username", "password"]) {
    const app = await worker();
    const execute = app.chrome.scripting.executeScript;
    app.chrome.scripting.executeScript = async injection => {
      const result = await execute(injection);
      if (injection.args.length === 3) result[0].result = part;
      return result;
    };
    app.chrome.commands.onCommand.emit("unrelated", app.tab);
    assert.deepEqual(app.requests, []);
    app.chrome.commands.onCommand.emit("fill-login", app.tab);
    const { request, port } = await until(() => app.requests[0]);
    assert.deepEqual(request, { version: 1, action: "login", token: sessionToken, origin: new URL(pageUrl).origin, part });
    port.onMessage.emit({ ok: true, ...fakeLogin });
    assert.equal((await until(app.state, state => !state.pending)).status, "filled");
    assert.deepEqual(app.injections[1].args[3], { [part]: fakeLogin[part] });
  }
  const app = await worker();
  app.chrome.commands.onCommand.emit("fill-totp", app.tab);
  const otp = await until(() => app.requests[0]);
  assert.equal(otp.request.action, "totp");
  app.chrome.tabs.onRemoved.emit(app.tab.id);
  assert.equal((await until(app.state, state => !state.pending)).status, "stale");
});

test("approved metadata is sanitized and an account selection never becomes a stored login", async () => {
  const app = await worker();
  const page = { tabId: app.tab.id, windowId: app.tab.windowId, url: pageUrl };
  const entry = { id: "c".repeat(64), vault: "d".repeat(64), title: "Work", username: "demo" };
  const list = app.send({ type: "vaults", ...page });
  (await until(() => app.requests[0])).port.onMessage.emit({
    ok: true, vaults: [{ id: entry.vault, name: "Team", locked: false }],
    entries: [{ ...entry, path: "/local", password: "example" }, { ...entry, vault: "e".repeat(64) }],
  });
  assert.deepEqual((await list).entries, [entry]);
  assert.deepEqual(app.local, {});
  await app.send({ ...page, type: "fill", action: "login", entry: entry.id, entryVault: entry.vault });
  const { port, request } = await until(() => app.requests[1]);
  assert.equal(request.entry, entry.id);
  assert.equal(request.vault, entry.vault);
  port.onMessage.emit({ ok: true, vault: entry.vault, ...fakeLogin });
  assert.equal((await until(app.state, state => !state.pending)).status, "filled");
  assert.deepEqual(Object.values(app.local), [entry.vault]);
});

test("creating an entry is explicit, vault-bound and never sends page values to desktop", async () => {
  const app = await worker();
  const vault = "d".repeat(64);
  await app.fill("create");
  assert.equal((await until(app.state, state => !state.pending)).status, "choose_create");
  assert.equal(app.requests.length, 0);
  const key = "vault:" + createHash("sha256").update(new URL(pageUrl).origin).digest("hex");
  app.local[key] = vault;
  for (const ready of [false, true]) {
    app.chrome.scripting.executeScript = async injection => {
      app.injections.push(injection);
      return [{ documentId: "original-document", frameId: 0,
        result: injection.args.length === 5 ? (ready ? "ready" : "no_form") : "filled" }];
    };
    await app.fill("create", vault);
    const { request, port } = await until(() => app.requests[Number(ready)]);
    assert.deepEqual(request, { action: "create", token: sessionToken, version: 1, origin: new URL(pageUrl).origin, vault,
      ...(ready ? { fillAfterCreate: true } : {}) });
    port.onMessage.emit(ready ? { ok: true, vault, ...fakeLogin } : { ok: true, created: true });
    assert.equal((await until(app.state, state => !state.pending)).status, ready ? "filled" : "created");
    assert.equal(app.injections.length, ready ? 3 : 1);
  }
});

test("temporary keychain errors preserve pairing and picker intent always reaches desktop", async () => {
  const app = await worker();
  const page = { tabId: app.tab.id, windowId: app.tab.windowId, url: pageUrl };
  const list = app.send({ type: "vaults", ...page });
  (await until(() => app.requests[0])).port.onMessage.emit({ ok: false, error: "pairing_storage" });
  assert.equal((await list).error, "pairing_storage");
  assert.equal(app.session[sessionKey], sessionToken);
  await app.send({ ...page, type: "fill", action: "login", picker: true });
  const { request, port } = await until(() => app.requests[1]);
  assert.equal(request.picker, true);
  port.onMessage.emit({ ok: false, error: "denied" });
  assert.equal((await until(app.state, state => !state.pending)).status, "denied");
});

test("a successful creation with a changed form reports the local entry without suggesting a retry", async () => {
  const app = await worker();
  const vault = "d".repeat(64);
  app.local["vault:" + createHash("sha256").update(new URL(pageUrl).origin).digest("hex")] = vault;
  app.chrome.scripting.executeScript = async ({ args }) => [{
    documentId: "original-document", frameId: 0, result: args.length === 5 ? "ready" : "stale",
  }];
  await app.fill("create", vault);
  (await until(() => app.requests[0])).port.onMessage.emit({ ok: true, vault, ...fakeLogin });
  assert.equal((await until(app.state, state => !state.pending)).status, "created_unfilled");
});

test("popup disambiguates vaults, withholds ambiguous selections and expires displayed labels", async (t) => {
  const html = await readFile(new URL("../extension/popup.html", import.meta.url), "utf8");
  const script = await readFile(new URL("../extension/popup.js", import.meta.url), "utf8");
  const { window } = new JSDOM(html, { pretendToBeVisual: true, runScripts: "outside-only", url: popupUrl });
  t.after(() => window.close());
  let expire;
  window.setTimeout = (callback, delay) => {
    if (delay === 15_000) expire = callback;
    return 1;
  };
  window.setInterval = () => 1;
  const vaults = ["a", "b"].map(c => ({ id: c.repeat(64), name: "Work", locked: false }));
  const entries = ["1", "2", "3"].map((c, i) => ({
    id: c.repeat(64), vault: vaults[i % 2].id, username: "demo", title: "Test", favorite: c.repeat(64), totp: i !== 1,
  }));
  window.chrome = {
    commands: { getAll: async () => [{ name: "fill-login", shortcut: "Ctrl+Shift+L" }] },
    i18n: { getMessage: key => key, getUILanguage: () => "en" },
    tabs: { query: async () => [{ id: 8, windowId: 3, url: pageUrl }] },
    runtime: { sendMessage: async msg => msg.type === "state"
      ? { paired: true, status: "paired" } : { vaults, entries, selected: "" } },
  };
  await window.eval("(async () => {" + script + "})()");
  const get = id => window.document.getElementById(id);
  await until(() => get("account").children.length === 3);
  const rows = get("account").children;
  assert.equal(rows[0].querySelector(".star").hidden, true);
  assert.equal(rows[2].querySelector(".star").hidden, true);
  assert.equal(rows[1].querySelector(".star").hidden, false);
  assert.equal(rows[1].querySelector(".otp").hidden, true);
  assert.match(rows[1].textContent, /demo.*Work.*bbbbbb/);
  assert.equal(get("login").title, "Ctrl+Shift+L");
  assert.equal(get("totp").title, "shortcut_unset");
  expire();
  await until(() => !get("reload").hidden);
  assert.equal(get("account").children.length, 0);
  assert.equal(get("vault").options.length, 0);
  assert.equal(get("vault-section").hidden, true);
  assert.equal(get("status").textContent, "list_expired");
});

test("site favorite is set only from a live grant, contains no labels, and scopes both shortcuts", async () => {
  const app = await worker();
  const page = { tabId: app.tab.id, windowId: app.tab.windowId, url: pageUrl };
  const entry = { id: "c".repeat(64), vault: "d".repeat(64), favorite: "e".repeat(64),
    username: "demo", title: "Work", totp: true };
  const reply = { ok: true, vaults: [{ id: entry.vault, name: "Team", locked: false }], entries: [entry] };
  const key = "vault:" + createHash("sha256").update(new URL(pageUrl).origin).digest("hex");
  const set = () => app.send({ type: "favorite", ...page, vault: "", entry: entry.id, entryVault: entry.vault });
  const denied = set();
  (await until(() => app.requests[0])).port.onMessage.emit({ ...reply, entries: [] });
  assert.equal((await denied).error, "stale");
  assert.deepEqual(app.local, {});
  const favorite = set();
  const query = await until(() => app.requests[1]);
  assert.equal(query.request.action, "vaults");
  query.port.onMessage.emit(reply);
  assert.equal((await favorite).favorite, entry.favorite);
  assert.deepEqual(app.local, { [key]: { vault: entry.vault, favorite: entry.favorite } });
  assert.deepEqual(app.injections, []);

  for (const action of ["login", "totp"]) {
    const index = app.requests.length;
    app.chrome.commands.onCommand.emit("fill-" + action, app.tab);
    const { request, port } = await until(() => app.requests[index]);
    assert.deepEqual(request, { version: 1, token: sessionToken, action, origin: new URL(pageUrl).origin,
      favorite: entry.favorite, vault: entry.vault });
    port.onMessage.emit({ ok: false, error: "favorite_missing" });
    assert.equal((await until(app.state, state => !state.pending)).status, "favorite_missing");
    assert.equal(app.requests.length, index + 1);
    assert.ok(app.injections.every(injection => injection.args.length === 3));
  }

  app.tab.url = "https://example.test/login";
  app.chrome.commands.onCommand.emit("fill-login", app.tab);
  const other = await until(() => app.requests[4]);
  assert.equal(other.request.favorite, undefined);
  assert.equal(other.request.vault, undefined);
  other.port.onMessage.emit({ ok: false, error: "denied" });
  await until(app.state, state => !state.pending);
  app.tab.url = pageUrl;

  const explicit = await app.send({ type: "fill", action: "login", ...page,
    vault: entry.vault, entry: "f".repeat(64), entryVault: entry.vault });
  assert.equal(explicit.accepted, true);
  const once = await until(() => app.requests[5]);
  assert.equal(once.request.entry, "f".repeat(64));
  assert.equal(once.request.favorite, undefined);
  once.port.onMessage.emit({ ok: false, error: "denied" });
  await until(app.state, state => !state.pending);
  assert.equal(app.local[key].favorite, entry.favorite);
  const remove = app.send({ type: "favorite", ...page, vault: entry.vault });
  (await until(() => app.requests[6])).port.onMessage.emit({ ...reply, entries: [] });
  assert.equal((await remove).favorite, undefined);
  assert.deepEqual(app.local, { [key]: entry.vault });
});

test("a damaged site preference blocks filling and leaves a way to reset it", async () => {
  const app = await worker();
  const page = { tabId: app.tab.id, windowId: app.tab.windowId, url: pageUrl };
  const key = "vault:" + createHash("sha256").update(new URL(pageUrl).origin).digest("hex");
  const vault = "a".repeat(64);
  app.local[key] = { vault, favorite: "truncated" };
  await app.fill("login", vault);
  assert.equal((await until(app.state, state => !state.pending)).status, "favorite_missing");
  assert.deepEqual(app.injections, []);
  assert.deepEqual(app.requests, []);
  const list = app.send({ type: "vaults", ...page, vault: "" });
  const vaults = [{ id: vault, name: "Team", locked: false }];
  (await until(() => app.requests[0])).port.onMessage.emit({ ok: true, vaults,
    entries: [{ id: "c".repeat(64), title: "Work", username: "Demo", vault }] });
  assert.deepEqual(await list, { vaults, entries: [], selected: "", invalidPreference: true });
  const reset = app.send({ type: "selectVault", ...page, vault: "" });
  (await until(() => app.requests[1])).port.onMessage.emit({ ok: true });
  assert.equal((await reset).selected, "");
  assert.deepEqual(app.local, {});
});

test("only explicit empty-list confirmation reports no matches", async () => {
  const app = await worker();
  for (const [reply, expected] of [
    [{ ok: false, error: "denied", empty: true }, "denied"],
    [{ ok: true }, "entries_ready"],
    [{ ok: true, empty: true }, "no_matches"],
  ]) {
    const index = app.requests.length;
    await app.fill("entries");
    (await until(() => app.requests[index])).port.onMessage.emit(reply);
    assert.equal((await until(app.state, state => !state.pending)).status, expected);
  }
  assert.deepEqual(app.injections, []);
});

test("vault reset removes a favorite only after revocation, navigation cancels a late star", async () => {
  const app = await worker();
  const page = { tabId: app.tab.id, windowId: app.tab.windowId, url: pageUrl };
  const key = "vault:" + createHash("sha256").update(new URL(pageUrl).origin).digest("hex");
  const vault = "a".repeat(64);
  const entry = { id: "b".repeat(64), favorite: "c".repeat(64), vault, title: "Demo", username: "demo" };
  const pref = { vault, favorite: "d".repeat(64) };
  app.local[key] = pref;
  const late = app.send({ type: "favorite", ...page, vault, entry: entry.id, entryVault: vault });
  const query = await until(() => app.requests[0]);
  app.chrome.tabs.onUpdated.emit(page.tabId, { status: "loading" });
  query.port.onMessage.emit({ ok: true, entries: [entry], vaults: [{ id: vault, name: "Test", locked: false }] });
  assert.ok((await late).error);
  assert.deepEqual(app.local[key], pref);
  const forget = app.send({ type: "selectVault", ...page, vault: "" });
  const removal = await until(() => app.requests[1]);
  assert.deepEqual(app.local[key], pref);
  assert.equal(removal.request.action, "forget");
  removal.port.onMessage.emit({ ok: true });
  assert.equal((await forget).selected, "");
  assert.deepEqual(app.local, {});
});

test("diagnostics are site-independent, distinguish connection failures and never initiate pairing", async () => {
  for (const [paired, error, expected] of [
    [false, "unpaired", "not_paired"], [true, "unpaired", "unpaired"], [true, null, "connected"],
    [true, "desktop_offline", "desktop_offline"], [true, "pairing_storage", "pairing_storage"],
    [true, "host_error", "host_error"], [true, "denied", "update_desktop"],
    [true, "session_changed", "session_changed"],
  ]) {
    const app = await worker({ paired });
    const check = app.send({ type: "diagnose" });
    const { request, port } = await until(() => app.requests[0]);
    assert.equal(request.action, "check");
    assert.deepEqual(Object.keys(request).sort(), ["action", "token", "version"]);
    if (error === "host_error") {
      app.chrome.runtime.lastError = { message: "private host details" };
      port.onDisconnect.emit();
    } else port.onMessage.emit(error ? { ok: false, error } : { ok: true });
    assert.deepEqual(await check, { status: expected });
    assert.equal((await app.state()).paired, paired && error !== "unpaired");
    assert.deepEqual(app.injections, []);
    assert.deepEqual(app.local, {});
  }
});

test("connection compatibility is protocol-based and never forwards arbitrary reply fields", async () => {
  for (const [metadata, expected] of [
    [{ protocol: 1, desktopVersion: "0.12.3" }, { status: "connected", desktopVersion: "0.12.3" }],
    [{ protocol: 2, desktopVersion: "1.0.0" }, { status: "update_extension", desktopVersion: "1.0.0" }],
    [{ protocol: 1, desktopVersion: "untrusted label" }, { status: "update_desktop" }],
    [{ protocol: "1", desktopVersion: "0.12.3" }, { status: "update_desktop" }],
  ]) {
    const app = await worker();
    const check = app.send({ type: "diagnose" });
    const { port } = await until(() => app.requests[0]);
    port.onMessage.emit({ ok: true, ...metadata, token: sessionToken, vaults: ["secret"], session: "private" });
    assert.deepEqual(await check, expected);
    assert.equal((await app.state()).paired, true);
    assert.deepEqual(app.injections, []);
  }
});

test("practice tab can only request diagnostics and never sees the pairing or a real login", async () => {
  const app = await worker();
  const url = `chrome-extension://${extensionId}/test.html`;
  app.chrome.runtime.getURL = name => `chrome-extension://${extensionId}/${name}`;
  const tab = { id: extensionId, url, tab: { id: 8 }, frameId: 0 };
  const emit = (type, sender = tab) => app.chrome.runtime.onMessage.emit(
    { type, action: "login", url: pageUrl, windowId: 3, tabId: 8 }, sender, () => assert.fail("unexpected response"),
  );
  for (const type of ["pair", "state", "fill", "vaults", "selectVault", "favorite"]) emit(type);
  emit("diagnose", { ...tab, frameId: 1 });
  emit("diagnose", { ...tab, url: url + "?query" });
  await setImmediate();
  assert.equal(app.requests.length, 0);
  const result = new Promise(resolve => app.chrome.runtime.onMessage.emit({ type: "diagnose" }, tab, resolve));
  const { request, port } = await until(() => app.requests[0]);
  assert.deepEqual(request, { action: "check", token: sessionToken, version: 1 });
  port.onMessage.emit({ ok: true, username: "secret", password: "secret" });
  assert.deepEqual(await result, { status: "connected" });
  assert.equal(app.injections.length, 0);
});

test("practice form uses the same detector, blocks submission and keeps the HTTPS boundary", async () => {
  const html = await readFile(new URL("../extension/test.html", import.meta.url), "utf8");
  const url = `chrome-extension://${extensionId}/test.html`;
  for (const target of [url, url + "?other", "http://example.test/test.html", url.replace(extensionId, "a".repeat(32))]) {
    const practice = page(html, target);
    if (target === url) {
      const csp = practice.document.querySelector("meta[http-equiv]").content;
      assert.match(csp, /form-action 'none'/);
      assert.match(csp, /connect-src 'none'/);
      assert.equal(practice.probe(), "ready");
      assert.equal(practice.fill(), "filled");
    } else assert.equal(practice.probe(), "no_form");
    practice.dom.window.close();
  }
});
