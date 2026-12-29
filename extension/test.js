import { fillPage } from "./fill.js";

const message = key => chrome.i18n.getMessage(key);
const run = document.getElementById("run");
const status = document.getElementById("status");
const form = document.querySelector("form");
document.documentElement.lang = chrome.i18n.getUILanguage();
document.title = message("test_fill") + " · Passmanager";
for (const element of document.querySelectorAll("[data-i18n]")) {
  element.textContent = message(element.dataset.i18n);
}
form.addEventListener("submit", event => event.preventDefault());
form.addEventListener("beforeinput", event => event.preventDefault());

run.addEventListener("click", async event => {
  if (!event.isTrusted || run.disabled) return;
  run.disabled = true;
  form.reset();
  status.textContent = message("checking");
  try {
    const reply = await chrome.runtime.sendMessage({ type: "diagnose" });
    if (reply.status !== "connected") {
      status.textContent = message(reply.status) || message("unavailable");
      return;
    }
    const id = crypto.randomUUID();
    const url = location.href;
    const demo = { username: "demo@example.test", password: "passmanager-demo" };
    const success = fillPage("login", id, url) === "ready" && fillPage("login", id, url, demo) === "filled";
    status.textContent = message(success ? "test_success" : "test_retry");
  } catch {
    status.textContent = message("unavailable");
  } finally {
    run.disabled = false;
  }
});
