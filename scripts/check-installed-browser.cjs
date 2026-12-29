// Run only in a disposable, signed-in desktop OS account with an empty Passmanager profile.
const assert = require("node:assert/strict");
const { execFileSync, spawn, spawnSync } = require("node:child_process");
const { createHash, createHmac } = require("node:crypto");
const fs = require("node:fs/promises");
const net = require("node:net");
const os = require("node:os");
const path = require("node:path");
const { setTimeout: delay } = require("node:timers/promises");
const { extensionId, extensionOrigin, host, openPopup, site, until } = require("./check-chromium.cjs");

const appId = "dev.passmanager.app";
const credentialService = appId + ".sync";
const pairingMarker = "browser-pairings-v1";
const manifestName = host + ".json";
const uninstallKey = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Passmanager";
const registryVendors = ["Google\\Chrome", "Microsoft\\Edge", "BraveSoftware\\Brave-Browser"];
const mac = process.platform === "darwin";
const masterPassword = "fixture-master-only";
const loginPassword = "fixture-login-only";
const username = "fixture-user";
const form = '<form method="post"><input autocomplete="username"><input type="password">' +
  '<input autocomplete="one-time-code"><button>Log in</button></form>';
const usage = "node scripts/check-installed-browser.cjs --disposable-user " +
  "<baseline-installer> <candidate-installer> <baseline-extension-dir> <candidate-extension-dir>\n" +
  "Windows: NSIS .exe and automated desktop UI. macOS: .dmg or .app and manual desktop UI.\n" +
  "Install Playwright with its full Chromium browser. CHROME_FOR_TESTING optionally selects a browser executable.";

async function exists(file) {
  try {
    await fs.lstat(file);
    return true;
  } catch (error) {
    if (error.code === "ENOENT") return false;
    throw error;
  }
}

function run(command, args, options = {}) {
  return execFileSync(command, args, {
    encoding: "utf8", stdio: ["ignore", "pipe", "pipe"], timeout: 120000, ...options,
  });
}

function probe(command, args, statuses = [0, 1]) {
  const result = spawnSync(command, args, { encoding: "utf8", timeout: 10000, windowsHide: true });
  assert.ifError(result.error);
  assert.ok(statuses.includes(result.status), command + " could not check for existing Passmanager state");
  return result;
}

function registryKey(hive, vendor) {
  return hive + "\\Software\\" + vendor + "\\NativeMessagingHosts\\" + host;
}

async function cleanEnvironment() {
  const home = os.userInfo().homedir;
  const config = mac ? path.join(home, "Library", "Application Support") : process.env.APPDATA;
  const local = mac ? config : process.env.LOCALAPPDATA;
  assert.ok(config && local && path.isAbsolute(config) && path.isAbsolute(local), "Missing OS app data directories");
  const configDir = path.join(config, appId);
  const localDir = path.join(local, appId);
  const vendors = ["Google/Chrome", "Microsoft Edge", "BraveSoftware/Brave-Browser"];
  const registered = mac
    ? vendors.map(vendor => path.join(config, vendor, "NativeMessagingHosts", manifestName))
    : [path.join(configDir, manifestName)];
  for (const target of new Set([configDir, localDir, ...registered])) {
    assert.ok(!await exists(target), "Use an empty, disposable account. Existing state: " + target);
  }
  if (mac) {
    assert.equal(os.homedir(), home, "Run this test in the actual disposable OS account");
    const result = probe("/usr/bin/security", ["find-generic-password", "-s", credentialService, "-a", pairingMarker], [0, 44]);
    assert.notEqual(result.status, 0, "The disposable Keychain already contains Passmanager pairing state");
  } else {
    assert.match(run("whoami.exe", ["/groups"]), /\bS-1-16-8192\b/,
      "Run the installed test with normal user privileges (medium integrity)");
    const installers = [
      uninstallKey,
      "Software\\passmanager\\Passmanager",
    ];
    for (const view of ["/reg:32", "/reg:64"]) {
      for (const hive of ["HKCU", "HKLM"]) {
        const keys = [...installers.map(key => hive + "\\" + key),
          ...[...registryVendors, "Chromium"].map(vendor => registryKey(hive, vendor))];
        for (const key of keys) {
          assert.notEqual(probe("reg.exe", ["query", key, view]).status, 0, "Existing registry state: " + key);
        }
      }
    }
    const credentials = probe("cmdkey.exe", ["/list"], [0]).stdout;
    assert.ok(!credentials.includes(credentialService), "The disposable Credential Manager already contains Passmanager state");
  }
  return { configDir, localDir, registered };
}

function installer(command, dir, uninstall = false) {
  const args = uninstall ? ["/S", "_?=" + dir] : ["/S", "/NS", "/D=" + dir];
  // NSIS requires the final path argument to be unquoted even when it contains spaces.
  run(command, args, { windowsVerbatimArguments: true, argv0: '"' + command + '"' });
}

async function install(packageFile, dir, version, replace) {
  if (mac) {
    const bundle = path.join(dir, "Passmanager.app");
    const dmg = path.extname(packageFile).toLowerCase() === ".dmg";
    const mount = path.join(dir, "mount");
    await fs.mkdir(dir, { recursive: true });
    if (dmg) run("hdiutil", ["attach", "-readonly", "-nobrowse", "-mountpoint", mount, packageFile]);
    try {
      if (replace) await fs.rm(bundle, { recursive: true });
      run("ditto", [dmg ? path.join(mount, "Passmanager.app") : packageFile, bundle]);
      run("codesign", ["--verify", "--deep", "--strict", bundle]);
      assert.equal(run("plutil", ["-extract", "CFBundleShortVersionString", "raw",
        path.join(bundle, "Contents", "Info.plist")]).trim(), version);
    } finally {
      if (dmg) run("hdiutil", ["detach", mount]);
    }
  } else {
    installer(packageFile, dir);
    const installedVersion = run("reg.exe", ["query", "HKCU\\" + uninstallKey, "/v", "DisplayVersion"]);
    assert.equal(/DisplayVersion\s+REG_SZ\s+(\S+)/.exec(installedVersion)?.[1], version);
  }
  assert.ok(await exists(appPath(dir)), "Installer did not place the executable in the test directory");
}

function appPath(dir) {
  return mac ? path.join(dir, "Passmanager.app", "Contents", "MacOS", "passmanager") : path.join(dir, "passmanager.exe");
}

async function extensionVersion(dir) {
  const manifest = JSON.parse(await fs.readFile(path.join(dir, "manifest.json"), "utf8"));
  const hash = createHash("sha256").update(Buffer.from(manifest.key, "base64")).digest("hex");
  const id = [...hash.slice(0, 32)].map(digit => String.fromCharCode(97 + parseInt(digit, 16))).join("");
  assert.equal(id, extensionId, "Unexpected extension identity");
  return manifest.version;
}

async function checkRegistration(profile, executable) {
  for (const file of profile.registered) {
    const manifest = JSON.parse(await fs.readFile(file, "utf8"));
    assert.deepEqual(manifest.allowed_origins, [extensionOrigin]);
    assert.equal(manifest.name, host);
    assert.equal(manifest.type, "stdio");
    assert.equal(path.normalize(manifest.path).replace(/^\\\\\?\\/, ""), executable);
  }
  if (!mac) {
    for (const vendor of registryVendors) {
      const key = registryKey("HKCU", vendor);
      assert.ok(run("reg.exe", ["query", key, "/ve"]).includes(profile.registered[0]), "Wrong manifest registry path");
    }
  }
}

async function readRegistration(profile) {
  return Promise.all(profile.registered.map(file => fs.readFile(file, "utf8")));
}

// WebView2 does not reliably write Chromium's DevToolsActivePort file.
async function availablePort() {
  const listener = net.createServer();
  await new Promise((resolve, reject) => {
    listener.once("error", reject);
    listener.listen(0, "127.0.0.1", resolve);
  });
  const { port } = listener.address();
  await new Promise(resolve => listener.close(resolve));
  return port;
}

async function startDesktop(chromium, dir, root) {
  const env = { ...process.env };
  let port;
  if (!mac) {
    // Limit the debugger to a temporary WebView2 profile and a dynamic loopback port.
    env.WEBVIEW2_USER_DATA_FOLDER = await fs.mkdtemp(path.join(root, "webview-"));
    port = await availablePort();
    env.WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = "--remote-debugging-address=127.0.0.1 --remote-debugging-port=" + port;
    delete env.WEBVIEW2_PIPE_FOR_SCRIPT_DEBUGGER;
  }
  const child = spawn(appPath(dir), [], { env, stdio: ["ignore", "ignore", "inherit"] });
  const result = new Promise((resolve, reject) => {
    child.once("error", reject);
    child.once("exit", (code, signal) => resolve({ code, signal }));
  });
  // Attach before awaiting the DevTools file, including for a launch that fails early.
  void result.catch(() => {});
  try {
    if (mac) return { child, result };
    const endpoint = "http://127.0.0.1:" + port;
    await Promise.race([
      until(async () => {
        const response = await fetch(endpoint + "/json/version", {
          signal: AbortSignal.timeout(1000), redirect: "error",
        }).catch(() => null);
        return response?.ok && (await response.json()).webSocketDebuggerUrl;
      }, "the desktop WebView2 debugger", 30000),
      result.then(({ code, signal }) => { throw Error("Desktop exited before startup: " + (code ?? signal)); }),
    ]);
    const browser = await chromium.connectOverCDP(endpoint, { timeout: 15000, noDefaults: true });
    const page = await until(() => browser.contexts().flatMap(c => c.pages())
      .find(p => /^https?:\/\/tauri\.localhost\//.test(p.url())), "the desktop window", 15000);
    page.setDefaultTimeout(15000);
    return { child, result, page };
  } catch (error) {
    if (!mac) {
      console.error("WebView2 profile created:", await exists(path.join(env.WEBVIEW2_USER_DATA_FOLDER, "EBWebView")));
      const tasks = spawnSync("tasklist.exe", ["/FI", "IMAGENAME eq msedgewebview2.exe"], { encoding: "utf8", timeout: 5000 });
      console.error("WebView2 runtime running:", tasks.stdout?.includes("msedgewebview2.exe"));
    }
    child.kill();
    await result.catch(() => {});
    throw error;
  }
}

async function stopDesktop(desktop) {
  if (desktop.page) {
    // The command normally closes the page before it can return an IPC response.
    void desktop.page.evaluate(() => window.__TAURI_INTERNALS__.invoke("quit_app")).catch(() => {});
  } else {
    console.log("Quit Passmanager with Command-Q to continue.");
  }
  const result = await until(() => Promise.race([desktop.result, delay(60)]), "Passmanager to quit", mac ? 90000 : 15000);
  assert.equal(result.code, 0, "Passmanager did not exit cleanly");
}

async function launchBrowser(chromium, profile, extension, version) {
  const context = await chromium.launchPersistentContext(profile, {
    executablePath: process.env.CHROME_FOR_TESTING || undefined,
    channel: "chromium",
    headless: true,
    timeout: 30000,
    args: [
      "--enable-unsafe-extension-debugging", "--disable-background-networking",
      "--host-resolver-rules=MAP * ~NOTFOUND", "--disable-extensions-except=" + extension,
      "--load-extension=" + extension,
    ],
  });
  try {
    let submissions = 0;
    await context.route("**/*", route => {
      const request = route.request();
      if (request.url().startsWith(extensionOrigin)) return route.continue();
      if (request.url() !== site) return route.abort();
      if (request.method() === "GET") return route.fulfill({ contentType: "text/html", body: form });
      submissions++;
      return route.abort();
    });
    const page = context.pages()[0] || await context.newPage();
    page.setDefaultTimeout(15000);
    await page.goto(site);
    const worker = await until(() => context.serviceWorkers().find(w => w.url() === extensionOrigin + "worker.js"),
      "the packaged extension service worker", 15000);
    assert.equal(await worker.evaluate(() => chrome.runtime.getManifest().version), version);
    return { context, page, get submissions() { return submissions; } };
  } catch (error) {
    await context.close();
    throw error;
  }
}

async function diagnose(browser, expected, retryStartup = false) {
  let popup = await openPopup(browser.context);
  let requestedTrust = false;
  const starting = ["host_error", "desktop_offline", "unavailable", "session_changed"];
  const results = [...starting, "connected", "not_paired", "unpaired", "disabled",
    "pairing_storage", "update_desktop", "update_extension", "expired"];
  await until(async () => {
    await popup.click("diagnose");
    const actual = await until(() => popup.read(JSON.stringify(results) +
      ".find(key => document.querySelector('#status').textContent === chrome.i18n.getMessage(key))"),
    "a connection check result");
    if (actual === expected) return true;
    if (mac && expected === "connected" && actual === "pairing_storage") {
      if (!requestedTrust) {
        console.log("In Settings → Browser access, choose Retry connection. Approve access to the disposable Keychain, then close Settings.");
        requestedTrust = true;
      }
      await delay(1500);
      popup = await openPopup(browser.context);
      return false;
    }
    if (retryStartup && starting.includes(actual)) return false;
    throw Error("Connection check returned " + actual + "; expected " + expected);
  }, "extension diagnosis " + expected, mac && expected === "connected" ? 90000 : retryStartup ? 25000 : 10000);
}

async function setting(desktop, action) {
  const { page } = desktop;
  if (!page) {
    console.log("In Passmanager Settings → Browser access, " + action.manual + ", then close Settings.");
    return;
  }
  await page.getByRole("button", { name: /^(Settings|Настройки)$/ }).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByRole("button", { name: action.label }).click();
  await dialog.getByRole("button", { name: action.result }).waitFor();
  await dialog.getByRole("button", { name: /^(Close|Закрыть)$/ }).click();
}

const enable = /^(Enable browser access|Включить доступ)$/;
const repair = /^(Restore browser access|Восстановить доступ)$/;
const disable = /^(Disable browser access|Отключить доступ)$/;

async function pair(desktop, browser, marker) {
  const popup = await openPopup(browser.context);
  await popup.click("connect");
  const code = await until(() => popup.read("document.querySelector('#pair-code').textContent || null"), "pairing code");
  if (desktop.page) {
    const page = desktop.page;
    await page.getByRole("button", { name: /^(Review request|Просмотреть запрос)$/ }).click();
    const dialog = page.getByRole("dialog");
    await dialog.locator("#browser-pairing-code").fill(code);
    await dialog.getByRole("checkbox").check();
    await dialog.getByRole("button", { name: /^(Confirm pairing|Подтвердить связь)$/ }).click();
  } else {
    console.log("Review the pairing request. Enter " + code + ", select Keep paired after restart, then confirm.");
  }
  await until(() => exists(marker), "the desktop to save a persistent pairing", mac ? 55000 : 15000);
  await diagnose(browser, "connected");
  const pairedPopup = await openPopup(browser.context);
  await until(() => pairedPopup.read("!document.querySelector('#vault-section').hidden"),
    "the paired extension to list the synthetic vault", mac ? 55000 : 15000);
}

function codeAt(seconds) {
  const counter = Buffer.alloc(8);
  counter.writeBigUInt64BE(BigInt(Math.floor(seconds / 30)));
  const digest = createHmac("sha1", Buffer.from("48656c6c6f21deadbeef", "hex")).update(counter).digest();
  return String((digest.readUInt32BE(digest[19] & 15) & 0x7fffffff) % 1000000).padStart(6, "0");
}

async function unlock(desktop) {
  if (desktop.page) {
    await desktop.page.locator("#unlock-password").fill(masterPassword);
    await desktop.page.getByRole("button", { name: /^(Unlock|Разблокировать)$/ }).click();
    await desktop.page.locator("#unlock-password").waitFor({ state: "hidden" });
  } else {
    console.log("Unlock Browser fixture using the synthetic master password " + masterPassword + ".");
  }
}

async function checkFill(desktop, browser, action) {
  const { page } = browser;
  const popup = await openPopup(browser.context);
  const field = page.locator(action === "login" ? "[type=password]" : "[autocomplete=one-time-code]");
  assert.equal(await field.inputValue(), "", "The field was filled before approval");
  const started = Date.now();
  await popup.click(action);
  if (desktop.page) {
    const dialog = desktop.page.getByRole("dialog");
    await dialog.getByText("https://example.test", { exact: true }).waitFor();
    assert.equal(await field.inputValue(), "", "The field was filled before approval");
    await dialog.getByRole("radio").check();
    await dialog.getByRole("button", { name: /^(Allow fill|Разрешить заполнение)$/ }).click();
  } else {
    console.log("Approve " + action + " for the synthetic Browser fixture login on https://example.test.");
  }
  const filled = await until(() => field.inputValue(), "approved " + action + " fill", mac ? 55000 : 15000);
  if (action === "login") {
    assert.equal(filled, loginPassword);
    assert.equal(await page.locator("[autocomplete=username]").inputValue(), username);
    assert.equal(await page.locator("[autocomplete=one-time-code]").inputValue(), "");
  } else {
    const valid = [];
    for (let second = Math.floor(started / 1000); second <= Math.ceil(Date.now() / 1000); second++) {
      valid.push(codeAt(second));
    }
    assert.ok(valid.includes(filled), "The extension did not fill a valid TOTP for the fixture");
  }
  assert.equal(page.url(), site, "The extension unexpectedly submitted the form");
  assert.equal(browser.submissions, 0, "The extension unexpectedly submitted the form");
}

async function main(args) {
  if (args.includes("--help")) {
    console.log(usage);
    return;
  }
  assert.ok(args[0] === "--disposable-user" && args.length === 5, usage);
  assert.ok(mac || process.platform === "win32", "Use a disposable Windows or macOS desktop account");
  if (mac) assert.ok(process.stdin.isTTY, "macOS requires an interactive desktop session");
  const [baseline, candidate, oldExtension, newExtension] = args.slice(1).map(file => path.resolve(file));
  for (const file of [baseline, candidate]) {
    assert.ok(await exists(file), "Missing installer: " + file);
    const valid = mac ? [".dmg", ".app"] : [".exe"];
    assert.ok(valid.includes(path.extname(file).toLowerCase()), "Wrong installer format: " + file);
  }
  const baselineVersion = await extensionVersion(oldExtension);
  const candidateVersion = await extensionVersion(newExtension);
  console.log("Extension versions:", baselineVersion, "→", candidateVersion);
  const profile = await cleanEnvironment();
  const { chromium } = require("playwright");
  const root = await fs.realpath(await fs.mkdtemp(path.join(os.tmpdir(), "pm-installed-")));
  const installed = path.join(root, "Installed Passmanager");
  const moved = path.join(root, "Relocated Passmanager");
  const extensionDir = path.join(root, "unpacked-extension");
  const browserProfile = path.join(root, "paired-browser");
  const cleanProfile = path.join(root, "clean-browser");
  const vault = path.join(root, "Browser fixture.kdbx");
  const marker = path.join(profile.localDir, pairingMarker);
  let desktop, browser;
  try {
    // KDBX fixture with one fictional login and a fixed six-digit TOTP configuration.
    const fixture = await fs.readFile(path.join(__dirname, "fixtures", "installed-browser.base64"), "utf8");
    await fs.writeFile(vault, Buffer.from(fixture, "base64"), { mode: 0o600, flag: "wx" });
    await fs.mkdir(path.dirname(profile.configDir), { recursive: true });
    await fs.mkdir(profile.configDir);
    await fs.writeFile(path.join(profile.configDir, "vaults.json"), JSON.stringify({ vaults: [vault] }), { flag: "wx" });
    if (mac) {
      for (const dir of [browserProfile, cleanProfile]) {
        await fs.mkdir(dir);
        // Chromium reads from its redirected user-data dir. Use the manifest directory written by Passmanager.
        await fs.symlink(path.dirname(profile.registered[0]), path.join(dir, "NativeMessagingHosts"));
      }
    }

    console.log("Checking a clean install and pairing the baseline extension.");
    await install(baseline, installed, baselineVersion, false);
    desktop = await startDesktop(chromium, installed, root);
    await fs.cp(oldExtension, extensionDir, { recursive: true });
    browser = await launchBrowser(chromium, browserProfile, extensionDir, baselineVersion);
    await diagnose(browser, "host_error");
    await setting(desktop, { label: enable, result: disable, manual: "enable browser access" });
    await until(async () => (await Promise.all(profile.registered.map(exists))).every(Boolean), "browser registration", mac ? 90000 : 15000);
    await checkRegistration(profile, appPath(installed));
    await diagnose(browser, "not_paired", true);
    await pair(desktop, browser, marker);
    const registration = await readRegistration(profile);
    const pairing = await fs.readFile(marker);
    await browser.context.close();
    browser = undefined;
    await stopDesktop(desktop);
    desktop = undefined;

    console.log("Replacing the desktop and extension in place and restarting both.");
    await install(candidate, installed, candidateVersion, true);
    await fs.rm(extensionDir, { recursive: true });
    await fs.cp(newExtension, extensionDir, { recursive: true });
    desktop = await startDesktop(chromium, installed, root);
    browser = await launchBrowser(chromium, browserProfile, extensionDir, candidateVersion);
    await diagnose(browser, "connected", true);
    const upgraded = await openPopup(browser.context);
    await until(() => upgraded.read("Array.from(document.querySelectorAll('#vault option')).some(o => " +
      "o.value.length === 64 && o.textContent.includes('Browser fixture'))"), "the original locked vault after upgrade");
    assert.deepEqual(await readRegistration(profile), registration);
    assert.deepEqual(await fs.readFile(marker), pairing);
    await unlock(desktop);
    await checkFill(desktop, browser, "login");
    await checkFill(desktop, browser, "totp");
    await browser.context.close();
    browser = undefined;
    await stopDesktop(desktop);
    desktop = undefined;

    console.log("Relocating the installed copy and checking explicit repair.");
    await fs.rename(installed, moved);
    desktop = await startDesktop(chromium, moved, root);
    browser = await launchBrowser(chromium, browserProfile, extensionDir, candidateVersion);
    assert.deepEqual(await readRegistration(profile), registration);
    await diagnose(browser, "host_error");
    await setting(desktop, { label: repair, result: disable, manual: "verify Restore browser access is offered and restore access" });
    await until(async () => (await readRegistration(profile)).every((entry, index) => entry !== registration[index]),
      "the repaired native host path", mac ? 90000 : 15000);
    await checkRegistration(profile, appPath(moved));
    await diagnose(browser, "connected", true);
    assert.deepEqual(await fs.readFile(marker), pairing);
    await browser.context.close();

    console.log("Checking a fresh browser profile with the repaired desktop.");
    browser = await launchBrowser(chromium, cleanProfile, extensionDir, candidateVersion);
    await diagnose(browser, "not_paired");
    const cleanPopup = await openPopup(browser.context);
    assert.equal(await cleanPopup.read("document.querySelector('#vault-section').hidden"), true);
    assert.equal(await browser.page.locator("[type=password]").inputValue(), "");
    await browser.context.close();

    browser = await launchBrowser(chromium, browserProfile, extensionDir, candidateVersion);
    await diagnose(browser, "connected");
    await setting(desktop, { label: disable, result: enable, manual: "disable browser access" });
    await until(async () => !await exists(marker) && !(await Promise.all(profile.registered.map(exists))).some(Boolean),
      "removal of test registration and pairing", mac ? 90000 : 15000);
    if (!mac) {
      for (const vendor of registryVendors) {
        const result = probe("reg.exe", ["query", registryKey("HKCU", vendor), "/ve"]);
        assert.ok(!result.stdout.includes(profile.registered[0]), "The installer left native host registry data");
      }
    }
    await diagnose(browser, "host_error");
    await browser.context.close();
    browser = undefined;
    await stopDesktop(desktop);
    desktop = undefined;
    console.log("Installed browser integration passed pairing, upgrade, login, TOTP, repair, fresh profile and disable checks.");
  } finally {
    await browser?.context.close().catch(() => {});
    if (desktop) {
      desktop.child.kill();
      await desktop.result.catch(() => {});
    }
    if (!mac) {
      if (await exists(moved)) await fs.rename(moved, installed);
      const uninstaller = path.join(installed, "uninstall.exe");
      if (await exists(uninstaller)) installer(uninstaller, installed, true);
    }
    await fs.rm(root, { force: true, recursive: true, maxRetries: 5 });
  }
}

main(process.argv.slice(2)).catch(error => {
  console.error(error);
  process.exitCode = 1;
});
