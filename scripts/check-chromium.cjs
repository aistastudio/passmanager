// Optional macOS smoke test. Never registers a host in the user's browser directories.
const assert = require("node:assert/strict");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const { setTimeout: delay } = require("node:timers/promises");
const { chromium } = require("playwright");

const extension = path.resolve(__dirname, "../extension");
const extensionId = "encoakhnddikoppeaccgnnoaoknkbcna";
const extensionOrigin = "chrome-extension://" + extensionId + "/";
const site = "https://example.test/login";
const host = "dev.passmanager.browser";
const desktop = process.env.PM_TEST_SOCKET;

function registerFixture(home, profile) {
  const executable = path.join(home, "fixture");
  if (desktop) {
    fs.writeFileSync(executable, `#!${process.execPath}
const socket = require("node:net").connect(${JSON.stringify(desktop)});
process.stdin.pipe(socket).pipe(process.stdout);
socket.on("end", () => process.stdin.pause());
`, { mode: 0o700 });
  } else fs.writeFileSync(executable, `#!${process.execPath}
const assert = require("node:assert/strict");
let bytes = Buffer.alloc(0);
process.stdin.on("data", chunk => {
  bytes = Buffer.concat([bytes,chunk]);
  if (bytes.length < 4 || bytes.length < 4 + bytes.readUInt32LE()) return;
  process.stdin.pause();
  const msg = JSON.parse(bytes.subarray(4));
  assert.equal(msg.version, 1);
  assert.match(msg.token, /^[a-f0-9]{64}$/);
  if (msg.action !== "pair") assert.equal(msg.origin, "https://example.test");
  const vault = "b".repeat(64);
  if (msg.action === "login") assert.equal(msg.vault, undefined);
  if (msg.action === "totp") assert.equal(msg.vault, vault);
  const results = {
    vaults: { ok: true, vaults: [{ id: vault, name: "Work", locked: false }] },
    forget: { ok: true },
    pair: { ok: true, persistent: true },
    login: { ok: true, vault, username: "demo", password: "fixture-only" },
    totp: { ok: true, vault, code: "012345" }
  };
  const reply = Buffer.from(JSON.stringify(results[msg.action]));
  const prefix = Buffer.alloc(4);
  prefix.writeUInt32LE(reply.length);
  setTimeout(() => process.stdout.write(Buffer.concat([prefix,reply])), msg.action === "pair" ? 1800 : 100);
});
`, { mode: 0o700 });
  const dir = path.join(profile, "NativeMessagingHosts");
  fs.mkdirSync(dir, { recursive: true });
  fs.writeFileSync(path.join(dir, host + ".json"), JSON.stringify({
    name: host, path: executable, description: "Test fixture", type: "stdio",
    allowed_origins: [extensionOrigin],
  }));
}

async function until(read) {
  const deadline = Date.now() + 10000;
  while (Date.now() < deadline) {
    const value = await read();
    if (value) return value;
    await delay(80);
  }
  throw Error("Timed out waiting for Chromium");
}

// The toolbar popup isn't part of Playwright's regular tab list.
async function openPopup(context) {
  const browser = await context.browser().newBrowserCDPSession();
  const targets = async type => (await browser.send("Target.getTargets", {
    filter: [{ type }],
  })).targetInfos;
  const tab = (await targets("tab")).find(t => t.url === site);
  await browser.send("Extensions.triggerAction", { id: extensionId, targetId: tab.targetId });
  const popup = await until(async () =>
    (await targets("page")).find(t => t.url === extensionOrigin + "popup.html"));
  const { sessionId } = await browser.send("Target.attachToTarget", {
    targetId: popup.targetId, flatten: false,
  });
  let sequence = 0;
  function send(method, params) {
    const id = ++sequence;
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => reject(Error("Popup timeout: " + method)), 5000);
      function receive(event) {
        if (event.sessionId !== sessionId) return;
        const message = JSON.parse(event.message);
        if (message.id !== id) return;
        clearTimeout(timer);
        browser.off("Target.receivedMessageFromTarget", receive);
        if (message.error) reject(Error(message.error.message));
        else resolve(message.result);
      }
      browser.on("Target.receivedMessageFromTarget", receive);
      browser.send("Target.sendMessageToTarget", {
        sessionId, message: JSON.stringify({ id, method, params }),
      }).catch(reject);
    });
  }
  async function read(expression) {
    return (await send("Runtime.evaluate", { expression, returnByValue: true })).result.value;
  }
  async function click(id) {
    const [x, y] = await until(() => read(`(() => {
      const button = document.querySelector("#${id}:enabled");
      if (!button || !button.checkVisibility()) return;
      const r = button.getBoundingClientRect();
      return [r.x + r.width / 2, r.y + r.height / 2];
    })()`));
    for (const type of ["mousePressed", "mouseReleased"]) {
      await send("Input.dispatchMouseEvent", { type, x, y, button: "left", clickCount: 1 });
    }
  }
  async function chooseWork() {
    const key = desktop ? "t" : "w";
    await until(() => read('!!document.querySelector("#vault:enabled")'));
    await read('document.getElementById("vault").focus()');
    for (const type of ["keyDown", "keyUp"]) {
      await send("Input.dispatchKeyEvent", { type, key, code: "Key" + key.toUpperCase(), text: type === "keyDown" ? key : "" });
    }
  }
  return { read, click, chooseWork };
}

async function main() {
  assert.equal(process.platform, "darwin");
  const home = fs.mkdtempSync(path.join(os.tmpdir(), "passmanager-chromium-"));
  const profile = path.join(home, "profile");
  let context;
  try {
    registerFixture(home, profile);
    context = await chromium.launchPersistentContext(profile, {
      executablePath: process.env.CHROME_FOR_TESTING || undefined,
      channel: "chromium", headless: true,
      env: { HOME: home, PATH: process.env.PATH, TMPDIR: home },
      args: [
        "--enable-unsafe-extension-debugging", "--disable-background-networking",
        "--host-resolver-rules=MAP * ~NOTFOUND", "--disable-extensions-except=" + extension,
        "--load-extension=" + extension,
      ],
    });
    context.setDefaultTimeout(10000);
    await context.route("**/*", route => route.request().url() === site
      ? route.fulfill({
        contentType: "text/html",
        body: '<form method="post"><input autocomplete="username"><input type="password">' +
          '<input autocomplete="one-time-code"><button>Log in</button></form>',
      }) : route.abort());
    const worker = context.serviceWorkers()[0] || await context.waitForEvent("serviceworker");
    assert.equal(worker.url(), extensionOrigin + "worker.js");
    const page = context.pages()[0];
    await page.goto(site);
    const popup = await openPopup(context);
    await popup.click("connect");
    await until(() => popup.read('document.getElementById("pair-code").innerText.length === 6'));
    await until(() => popup.read('!!document.querySelector("#login:enabled")'));
    if (desktop) {
      await popup.click("diagnose");
      await until(() => popup.read('document.getElementById("status").textContent === chrome.i18n.getMessage("connected")'));
      await popup.click("entries");
      await until(() => popup.read('document.querySelector("#account .title")?.textContent === "demo"'));
      await popup.click("account .star");
      await until(() => popup.read('!!document.querySelector("#account .starred")'));
      const saved = await worker.evaluate(() => chrome.storage.local.get(null));
      const [preference] = Object.values(saved);
      assert.deepEqual(Object.keys(preference).sort(), ["favorite", "vault"]);
      assert.match(preference.favorite, /^[0-9a-f]{64}$/);
      assert.match(preference.vault, /^[0-9a-f]{64}$/);
    } else {
      // Emulate session storage loss on restart. The worker must recover the
      // trusted profile key, with no plaintext token in durable extension storage.
      await worker.evaluate(() => chrome.storage.session.clear());
    }
    await popup.click(desktop ? "account .fill" : "login");
    await page.waitForFunction(password => document.querySelector("[type=password]").value === password, desktop ? "example-password" : "fixture-only");
    assert.equal(await page.locator("[autocomplete=username]").inputValue(), "demo");
    assert.equal(await page.locator("[autocomplete=one-time-code]").inputValue(), "");
    await until(() => popup.read('document.getElementById("vault").value.length === 64'));
    await popup.click(desktop ? "account .otp" : "totp");
    await page.waitForFunction(() => document.querySelector("[autocomplete=one-time-code]").value.length === 6);
    if (!desktop) assert.equal(await page.locator("[autocomplete=one-time-code]").inputValue(), "012345");
    await popup.click("forget");
    await until(() => popup.read('document.getElementById("vault").options.length > 1 && document.getElementById("vault").value === "" && document.getElementById("forget").hidden'));
    await popup.chooseWork();
    await until(() => popup.read('document.getElementById("vault").value.length === 64 && !document.getElementById("forget").hidden'));
    const preferences = await worker.evaluate(() => chrome.storage.local.get(null));
    assert.deepEqual(Object.values(preferences), [await popup.read('document.getElementById("vault").value')]);
    assert.match(Object.keys(preferences)[0], /^vault:[a-f0-9]{64}$/);
    assert.equal(page.url(), site);
    console.log("Chromium popup,", desktop ? "Rust desktop and approved accounts," : "Native Messaging fixture,", "login, TOTP, reset and manual vault selection passed");
  } finally {
    await context?.close();
    fs.rmSync(home, { recursive: true, force: true });
  }
}
main().catch(error => {
  console.error(error);
  process.exitCode = 1;
});
