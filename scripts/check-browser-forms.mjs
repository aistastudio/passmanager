import assert from "node:assert/strict";
import { test } from "node:test";
import { JSDOM } from "jsdom";
import { fillPage } from "../extension/fill.js";

const pageUrl = "https://example.test:8443/login";
const username = '<input name="username" autocomplete="username">';
const password = '<input name="password" type="password" autocomplete="current-password">';
const usernameOnly = { username: "test@example.test" };
const passwordOnly = { password: "example test password" };

function form(t, inputs, action = "login") {
  const { window } = new JSDOM(
    '<form action="/session" method="post">' + inputs + '<button>Continue</button></form>',
    { url: pageUrl, pretendToBeVisual: true, runScripts: "outside-only" },
  );
  t.after(() => window.close());
  const { document } = window;
  const fields = () => Array.from(document.querySelectorAll("input"));
  window.setTimeout = () => 0;
  window.HTMLElement.prototype.checkVisibility = function () {
    return !this.closest('[style*="display:none"]');
  };
  window.HTMLElement.prototype.getBoundingClientRect = function () {
    const index = fields().indexOf(this);
    return { left: 10, right: 100, top: index * 30, bottom: index * 30 + 24 };
  };
  document.elementFromPoint = (_x, y) => fields()[Math.floor(y / 30)];
  const inject = window.eval("(" + fillPage.toString() + ")");
  return {
    document,
    fields,
    probe: () => inject(action, "request-id", pageUrl),
    fill: (credentials, requestedAction = action) => inject(requestedAction, "request-id", pageUrl, credentials),
    values: () => fields().map((field) => field.value),
  };
}

test("separate login steps accept only the credential explicitly marked by autocomplete", (t) => {
  for (const [markup, expected, credentials] of [
    [username, "username", usernameOnly],
    [password, "password", passwordOnly],
    [username + password, "ready", { ...usernameOnly, ...passwordOnly }],
  ]) {
    const site = form(t, markup);
    let inputs = 0;
    site.document.querySelector("form").addEventListener("input", () => inputs++);
    site.document.querySelector("form").addEventListener("submit", () => assert.fail("Unexpected submission"));
    assert.equal(site.probe(), expected);
    assert.equal(site.fill(credentials), "filled");
    assert.deepEqual(site.values(), Object.values(credentials));
    assert.equal(inputs, Object.keys(credentials).length);
    assert.equal(site.fill(credentials), "stale");
  }
});

test("login steps decline ambiguous, registration and password-change forms", (t) => {
  for (const markup of [
    '<input type="email" name="username">',
    '<input type="password" name="password">',
    username + '<input hidden type="password">',
    username + username,
    '<input value="other" type="hidden" name="username">' + password,
    '<input value="other" type="email" disabled>' + password,
    '<input value="other" autocomplete="username" readonly>' + password,
    '<input value="other" hidden name="userId">' + username + password,
    password + '<input type="password" hidden autocomplete="new-password">',
    '<h2>Change your password</h2>' + password,
    '<label>Create an account ' + username + "</label>",
    '<input hidden autocomplete="new-password">' + username,
  ]) {
    const site = form(t, markup);
    assert.equal(site.probe(), "no_form", markup);
  }
});

test("a login approval is tied to the exact original step and part", (t) => {
  for (const mutate of [
    (site) => { site.fields()[0].outerHTML = username; },
    (site) => { site.fields()[0].setAttribute("autocomplete", "off"); },
    (site) => { site.fields()[0].name = "another-user"; },
    (site) => { site.fields()[0].hidden = true; },
    (site) => { site.fields()[0].value = "typed@example.test"; },
    (site) => { site.document.querySelector("button").insertAdjacentHTML("beforebegin", password); },
  ]) {
    const site = form(t, username);
    assert.equal(site.probe(), "username");
    mutate(site);
    const values = site.values();
    assert.equal(site.fill(usernameOnly), "stale");
    assert.deepEqual(site.values(), values);
  }
  for (const markup of [username, password]) {
    const site = form(t, markup);
    assert.ok(["username", "password"].includes(site.probe()));
    assert.equal(site.fill({ ...usernameOnly, ...passwordOnly }), "no_form");
    assert.deepEqual(site.values(), [""]);
  }
  const mixed = form(t, username + '<input autocomplete="one-time-code">', "totp");
  assert.equal(mixed.probe(), "ready");
  assert.equal(mixed.fill(usernameOnly, "login"), "stale");
  assert.deepEqual(mixed.values(), ["", ""]);
});

function otpSlots(count) {
  const first = '<input autocomplete="one-time-code" inputmode="numeric" maxlength="1">';
  return first + '<input inputmode="numeric" maxlength="1">'.repeat(count - 1);
}

test("segmented TOTP writes each digit in order and preserves leading zeroes", (t) => {
  for (const code of ["012345", "0123456", "01234567"]) {
    const site = form(t, otpSlots(code.length), "totp");
    let inputs = 0;
    site.document.querySelector("form").addEventListener("input", () => inputs++);
    assert.equal(site.probe(), "ready");
    assert.equal(site.fill({ code }), "filled");
    assert.deepEqual(site.values(), Array.from(code));
    assert.equal(inputs, code.length);
  }
});

test("segmented TOTP validates every slot and the complete code before writing", (t) => {
  for (const markup of [
    otpSlots(5), otpSlots(9), otpSlots(6).replace(' autocomplete="one-time-code"', ""),
    otpSlots(6).replace('<input inputmode="numeric"', '<input readonly inputmode="numeric"'),
    '<input maxlength="1">' + otpSlots(6),
  ]) {
    assert.equal(form(t, markup, "totp").probe(), "no_form", markup);
  }
  for (const code of ["01234", "0123456", "012x45"]) {
    const site = form(t, otpSlots(6), "totp");
    assert.equal(site.probe(), "ready");
    assert.equal(site.fill({ code }), "no_form");
    assert.deepEqual(site.values(), ["", "", "", "", "", ""]);
  }
  for (const mutate of [
    (slot) => slot.replaceWith(slot.cloneNode()),
    (slot) => { slot.readOnly = true; },
    (slot) => { slot.maxLength = 2; },
    (slot) => { slot.value = "9"; },
    (slot) => { slot.setAttribute("autocomplete", "username"); },
  ]) {
    const site = form(t, otpSlots(6), "totp");
    assert.equal(site.probe(), "ready");
    mutate(site.fields().at(-1));
    const values = site.values();
    assert.equal(site.fill({ code: "012345" }), "stale");
    assert.deepEqual(site.values(), values);
  }
});
