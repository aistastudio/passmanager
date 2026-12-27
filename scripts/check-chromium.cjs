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

function registerFixture(home, profile) {
  const executable = path.join(home, "fixture");
  fs.writeFileSync(executable, `#!${process.execPath}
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
    pair: { ok: true },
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
      if (!button) return;
      const r = button.getBoundingClientRect();
      return [r.x + r.width / 2, r.y + r.height / 2];
    })()`));
    for (const type of ["mousePressed", "mouseReleased"]) {
      await send("Input.dispatchMouseEvent", { type, x, y, button: "left", clickCount: 1 });
    }
  }
  async function chooseWork() {
    await until(() => read('!!document.querySelector("#vault:enabled")'));
    await read('document.getElementById("vault").focus()');
    for (const type of ["keyDown", "keyUp"]) {
      await send("Input.dispatchKeyEvent", { type, key: "w", code: "KeyW", text: type === "keyDown" ? "w" : "" });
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
    await popup.click("login");
    await page.waitForFunction(() => document.querySelector("[type=password]").value === "fixture-only");
    assert.equal(await page.locator("[autocomplete=username]").inputValue(), "demo");
    assert.equal(await page.locator("[autocomplete=one-time-code]").inputValue(), "");
    await until(() => popup.read('document.getElementById("vault").value === "b".repeat(64)'));
    await popup.click("totp");
    await page.waitForFunction(() => document.querySelector("[autocomplete=one-time-code]").value === "012345");
    await popup.click("forget");
    await until(() => popup.read('document.getElementById("vault").value === "" && document.getElementById("forget").hidden'));
    await popup.chooseWork();
    await until(() => popup.read('document.getElementById("vault").value === "b".repeat(64) && !document.getElementById("forget").hidden'));
    const preferences = await worker.evaluate(() => chrome.storage.local.get(null));
    assert.deepEqual(Object.values(preferences), ["b".repeat(64)]);
    assert.match(Object.keys(preferences)[0], /^vault:[a-f0-9]{64}$/);
    assert.equal(page.url(), site);
    console.log("Chromium popup, Native Messaging fixture, login, TOTP, reset and manual vault selection passed");
  } finally {
    await context?.close();
    fs.rmSync(home, { recursive: true, force: true });
  }
}
main().catch(error => {
  console.error(error);
  process.exitCode = 1;
});
