// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { setLanguage } from "../i18n/language";
import App from "./App";
import { api } from "./lib/api";
import { browserAccess, type BrowserRequest } from "./lib/browser";
import { createMockApi } from "./lib/mock";

const pairing: BrowserRequest = { id: "pair", action: "pair", origin: null, choices: [], secondsLeft: 60 };
const login: BrowserRequest = {
  id: "login", action: "login", origin: "https://example.test:7443", secondsLeft: 60,
  choices: [{ id: "opaque", title: "Test account", username: "test@example.test", vault: "Work", path: "/vaults/work.kdbx", group: "Web / Mail" }],
};
const listeners = new Set<() => void>();
const flush = () => act(async () => {});
const click = (name: string) => fireEvent.click(screen.getByRole("button", { name }));
let pending: BrowserRequest | null;

function publish(request: BrowserRequest | null) {
  return act(async () => {
    pending = request;
    listeners.forEach((listener) => listener());
  });
}

beforeEach(() => {
  setLanguage("ru");
  vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));
  Object.assign(api, createMockApi());
  pending = null;
  vi.spyOn(browserAccess, "available").mockReturnValue(true);
  vi.spyOn(browserAccess, "status").mockResolvedValue({ enabled: false, paired: 0, cleanup: false });
  vi.spyOn(browserAccess, "onChange").mockImplementation(async (listener) => {
    listeners.add(listener);
    return () => { listeners.delete(listener); };
  });
  vi.spyOn(browserAccess, "pending").mockImplementation(async () => pending);
  vi.spyOn(browserAccess, "respond").mockImplementation(async () => {
    pending = null;
    listeners.forEach((listener) => listener());
  });
});

afterEach(() => {
  cleanup();
  setLanguage("ru");
  localStorage.clear();
  listeners.clear();
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

test("наружный запрос не мешает другому диалогу и связывается только после ввода и отправки кода", async () => {
  render(<App />);
  await flush();
  click("Настройки");
  await publish(pairing);
  expect(screen.getAllByRole("dialog")).toHaveLength(1);
  expect(screen.queryByRole("button", { name: "Просмотреть запрос" })).toBeNull();
  click("Отмена");
  click("Просмотреть запрос");
  const dialog = screen.getByRole("dialog", { name: "Связать расширение Passmanager" });
  const submit = within(dialog).getByRole<HTMLButtonElement>("button", { name: "Подтвердить связь" });
  expect(submit.disabled).toBe(true);
  const code = within(dialog).getByLabelText("Код связывания");
  fireEvent.change(code, { target: { value: "abcdeG" } });
  expect(submit.disabled).toBe(true);
  fireEvent.change(code, { target: { value: "aB12Cd" } });
  expect(browserAccess.respond).not.toHaveBeenCalled();
  fireEvent.click(submit);
  await flush();
  expect(browserAccess.respond).toHaveBeenCalledExactlyOnceWith("pair", null, "ab12cd", false);
  expect(screen.queryByRole("dialog")).toBeNull();
});

test("неудачное связывание завершает запрос и показывает локализованную ошибку", async () => {
  vi.mocked(browserAccess.respond).mockRejectedValueOnce("invalid");
  pending = pairing;
  render(<App />);
  await flush();
  click("Просмотреть запрос");
  fireEvent.change(screen.getByLabelText("Код связывания"), { target: { value: "abcdef" } });
  click("Подтвердить связь");
  await flush();
  expect(screen.getByRole("alert").textContent).toContain("Код не совпал или срок запроса истёк");
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(screen.queryByRole("button", { name: "Просмотреть запрос" })).toBeNull();
});

test.each([
  ["login", "Заполнить логин и пароль"],
  ["totp", "Заполнить одноразовый код (TOTP)"],
] as const)("%s ждёт обычной разблокировки и требует выбора записи для точного origin", async (action, title) => {
  await api.lockAllVaults();
  pending = { ...login, action };
  vi.mocked(browserAccess.pending).mockImplementation(async () => {
    const vaults = await api.listVaults();
    if (pending && pending.action !== "pair" && vaults.every((vault) => vault.locked)) return { ...pending, choices: [] };
    return pending;
  });
  render(<App />);
  await flush();
  expect(screen.getByText("Разблокируйте базу, чтобы продолжить.")).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Просмотреть запрос" })).toBeNull();
  expect(screen.queryByText("Test account")).toBeNull();
  click("Работа");
  fireEvent.change(screen.getByLabelText("Мастер-пароль"), { target: { value: "demo" } });
  click("Разблокировать");
  await flush();
  expect(browserAccess.respond).not.toHaveBeenCalled();
  const dialog = screen.getByRole("dialog", { name: title });
  const submit = within(dialog).getByRole<HTMLButtonElement>("button", { name: "Разрешить заполнение" });
  expect(within(dialog).getByText("https://example.test:7443")).toBeTruthy();
  expect(submit.disabled).toBe(true);
  const shortcut = new KeyboardEvent("keydown", { key: "n", ctrlKey: true, cancelable: true });
  fireEvent(window, shortcut);
  expect(shortcut.defaultPrevented).toBe(true);
  fireEvent.click(within(dialog).getByRole("radio", { name: /Test account.*test@example.test/ }));
  expect(browserAccess.respond).not.toHaveBeenCalled();
  fireEvent.click(submit);
  await flush();
  expect(browserAccess.respond).toHaveBeenCalledExactlyOnceWith("login", "opaque", null, false);
});

test("запрос истекает даже в открытом диалоге и не возобновляется при возвращении в окно", async () => {
  vi.useFakeTimers();
  pending = { ...pairing, secondsLeft: 1 };
  render(<App />);
  await flush();
  click("Просмотреть запрос");
  fireEvent.change(screen.getByLabelText("Код связывания"), { target: { value: "abcdef" } });
  await act(async () => { await vi.advanceTimersByTimeAsync(1_000); });
  expect(screen.queryByRole("dialog")).toBeNull();
  fireEvent.focus(window);
  await flush();
  expect(screen.queryByRole("button", { name: "Просмотреть запрос" })).toBeNull();
  expect(browserAccess.respond).not.toHaveBeenCalled();
});

test("автоблокировка скрывает диалог, после перемонтирования в нём нет прежнего выбора", async () => {
  localStorage.setItem("passmanager.preferences.v1", JSON.stringify({ idleMinutes: 1 }));
  const idleLock = api.idleLock;
  vi.spyOn(api, "idleLock").mockImplementation((...args) => {
    pending = null;
    return idleLock(...args);
  });
  vi.useFakeTimers();
  render(<App />);
  await flush();
  await act(async () => { await vi.advanceTimersByTimeAsync(30_000); });
  await publish(login);
  fireEvent.click(screen.getByRole("radio", { name: /Test account/ }));
  await act(async () => { await vi.advanceTimersByTimeAsync(30_001); });
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(screen.queryByText("Test account")).toBeNull();
  expect(screen.queryByText("Заполнить логин и пароль")).toBeNull();
  expect(browserAccess.respond).not.toHaveBeenCalled();
  await publish({ ...login, id: "new-login" });
  expect(screen.getByText("Разблокируйте базу, чтобы продолжить.")).toBeTruthy();
  click("Работа");
  fireEvent.change(screen.getByLabelText("Мастер-пароль"), { target: { value: "demo" } });
  click("Разблокировать");
  await flush();
  expect(screen.getByRole<HTMLInputElement>("radio", { name: /Test account/ }).checked).toBe(false);
  expect(screen.getByRole<HTMLButtonElement>("button", { name: "Разрешить заполнение" }).disabled).toBe(true);
});

test("запрос можно отклонить при закрытых базах без передачи записи или кода", async () => {
  await api.lockAllVaults();
  pending = { ...login, choices: [] };
  render(<App />);
  await flush();
  click("Отклонить");
  await flush();
  expect(browserAccess.respond).toHaveBeenCalledExactlyOnceWith("login", null, null, false);
  expect(screen.queryByRole("button", { name: "Отклонить" })).toBeNull();
});

test("native settings opt in, report English session count, revoke and turn access off", async () => {
  setLanguage("en");
  const enable = vi.spyOn(browserAccess, "enable").mockImplementation(async (enabled) => ({ enabled, paired: enabled ? 2 : 0, cleanup: false }));
  const revoke = vi.spyOn(browserAccess, "revoke").mockResolvedValue({ enabled: true, paired: 0, cleanup: false });
  render(<App />);
  await flush();
  expect(enable).not.toHaveBeenCalled();
  click("Settings");
  await flush();
  click("Enable browser access");
  await flush();
  expect(screen.getByText("Paired browser sessions: 2")).toBeTruthy();
  click("Revoke all pairings");
  await flush();
  expect(screen.getByText("Paired browser sessions: 0")).toBeTruthy();
  expect(revoke).toHaveBeenCalledOnce();
  click("Disable browser access");
  await flush();
  expect(screen.getByRole("button", { name: "Enable browser access" })).toBeTruthy();
  expect(enable.mock.calls).toEqual([[true], [false]]);
});

test("a moved app offers explicit repair without revoking pairings or enabling automatically", async () => {
  vi.mocked(browserAccess.status).mockResolvedValue({ enabled: false, paired: 0, repair: true, cleanup: false });
  const enable = vi.spyOn(browserAccess, "enable").mockResolvedValue({ enabled: true, paired: 1, cleanup: false });
  const revoke = vi.spyOn(browserAccess, "revoke");
  render(<App />);
  await flush();
  click("Настройки");
  await flush();
  expect(screen.getByRole("alert").textContent).toContain("переместили или переустановили");
  expect(screen.queryByRole("button", { name: "Повторить удаление" })).toBeNull();
  expect(enable).not.toHaveBeenCalled();
  click("Восстановить доступ");
  await flush();
  expect(enable.mock.calls).toEqual([[true]]);
  expect(revoke).not.toHaveBeenCalled();
  expect(screen.queryByRole("alert")).toBeNull();
  expect(screen.getByRole("button", { name: "Отключить доступ" })).toBeTruthy();
});

test("settings can retry native registration removal after access is disabled", async () => {
  setLanguage("en");
  vi.mocked(browserAccess.status).mockResolvedValue({ enabled: true, paired: 1, cleanup: false });
  const enable = vi.spyOn(browserAccess, "enable")
    .mockResolvedValueOnce({ enabled: false, paired: 0, cleanup: true })
    .mockResolvedValueOnce({ enabled: false, paired: 0, cleanup: false });
  render(<App />);
  await flush();
  click("Settings");
  await flush();
  click("Disable browser access");
  await flush();
  expect(screen.getByRole("alert").textContent).toContain("Browser access is off. Finish removing the browser registration.");
  expect(screen.queryByRole("button", { name: "Revoke all pairings" })).toBeNull();
  click("Retry removal");
  await flush();
  expect(enable.mock.calls).toEqual([[false], [false]]);
  expect(screen.queryByRole("alert")).toBeNull();
  expect(screen.queryByRole("button", { name: "Retry removal" })).toBeNull();
});

test("путь к группе различает одинаковые записи в одной базе", async () => {
  const first = login.choices[0];
  pending = { ...login, choices: [first, { ...first, id: "other", group: "Archive / Mail" }] };
  render(<App />);
  await flush();
  const dialog = screen.getByRole("dialog", { name: "Заполнить логин и пароль" });
  expect(within(dialog).getByRole("radio", { name: /Test account.*Work.*Web \/ Mail/ })).toBeTruthy();
  fireEvent.click(within(dialog).getByRole("radio", { name: /Test account.*Work.*Archive \/ Mail/ }));
  click("Разрешить заполнение");
  await flush();
  expect(browserAccess.respond).toHaveBeenCalledExactlyOnceWith("login", "other", null, false);
});

test("демо не показывает настройки доступа и не запускает обмен с расширением", async () => {
  vi.mocked(browserAccess.available).mockReturnValue(false);
  render(<App />);
  await flush();
  click("Настройки");
  expect(screen.queryByRole("heading", { name: "Доступ из браузера" })).toBeNull();
  expect(browserAccess.pending).not.toHaveBeenCalled();
  expect(browserAccess.onChange).not.toHaveBeenCalled();
});

test("запрос к закрытой базе открывает её разблокировку, даже если доступна другая база", async () => {
  render(<App />);
  await flush();
  expect((await api.listVaults()).some(v => !v.locked)).toBe(true);
  await publish({ ...login, vaultId: "vault-work", choices: [] });
  expect(screen.getByText("Разблокируйте базу «Работа», чтобы продолжить.")).toBeTruthy();
  expect(screen.getByLabelText("Мастер-пароль")).toBeTruthy();
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(browserAccess.respond).not.toHaveBeenCalled();
});

test("запоминание разрешения требует отдельного согласия для каждого запроса", async () => {
  render(<App />);
  await flush();
  await publish(login);
  const remember = () => screen.getByRole<HTMLInputElement>("checkbox", { name: /Не спрашивать снова до блокировки/ });
  expect(remember().checked).toBe(false);
  fireEvent.click(screen.getByRole("radio", { name: /Test account/ }));
  fireEvent.click(remember());
  click("Разрешить заполнение");
  await flush();
  expect(browserAccess.respond).toHaveBeenCalledExactlyOnceWith("login", "opaque", null, true);
  await publish({ ...login, id: "otp", action: "totp" });
  expect(remember().checked).toBe(false);
  expect(screen.getByRole<HTMLInputElement>("radio", { name: /Test account/ }).checked).toBe(false);
});

test("постоянная связь с браузером требует отдельного согласия", async () => {
  pending = { ...pairing, client: "Brave" };
  render(<App />);
  await flush();
  click("Просмотреть запрос");
  const check = screen.getByRole<HTMLInputElement>("checkbox", { name: /Сохранить связь с Brave/ });
  expect(check.checked).toBe(false);
  fireEvent.click(check);
  fireEvent.change(screen.getByLabelText("Код связывания"), { target: { value: "123abc" } });
  click("Подтвердить связь");
  await flush();
  expect(browserAccess.respond).toHaveBeenCalledExactlyOnceWith("pair", null, "123abc", true);
});

test("отдельный отзыв показа логина и связи с одним браузером", async () => {
  const status = { enabled: true, paired: 1, cleanup: false,
    devices: [{ id: "device1", client: "Chrome", persistent: true, lastUsed: 12345000 }] };
  vi.mocked(browserAccess.status).mockResolvedValue({ ...status,
    grants: [{ id: "grant1", deviceId: "device1", vault: "Work", title: "Work mail", origin: login.origin, action: "entries" }] });
  const revokeGrant = vi.spyOn(browserAccess, "revokeGrant").mockResolvedValue(status);
  const revokeDevice = vi.spyOn(browserAccess, "revokeDevice").mockResolvedValue({ enabled: true, paired: 0, cleanup: false });
  render(<App />);
  await flush();
  click("Настройки");
  await flush();
  expect(screen.getByText("Work mail")).toBeTruthy();
  click("Отозвать");
  await flush();
  expect(revokeGrant).toHaveBeenCalledExactlyOnceWith("grant1");
  expect(screen.queryByText("Work mail")).toBeNull();
  click("Отключить браузер");
  await flush();
  expect(revokeDevice).toHaveBeenCalledExactlyOnceWith("device1");
  expect(screen.getByText("Связанных сеансов браузера: 0")).toBeTruthy();
});

test("список разрешается только для отмеченных записей и не даёт разрешения на пароль", async () => {
  pending = { ...login, action: "entries", choices: [...login.choices, { ...login.choices[0], id: "other", title: "Other" }] };
  render(<App />);
  await flush();
  expect(screen.getByRole<HTMLButtonElement>("button", { name: "Разрешить показ" }).disabled).toBe(true);
  fireEvent.click(screen.getByRole("checkbox", { name: /Test account/ }));
  click("Разрешить показ");
  await flush();
  expect(browserAccess.respond).toHaveBeenCalledExactlyOnceWith("login", '["opaque"]', null, false);
});

test("создание из расширения открывает редактор с адресом сайта и ждёт создания записи", async () => {
  pending = { ...login, action: "create", vaultId: "vault-personal", choices: [], fillAfterCreate: true };
  render(<App />);
  await flush();
  click("Открыть редактор");
  await flush();
  expect((screen.getByLabelText("Сайт") as HTMLInputElement).value).toBe(login.origin);
  expect(browserAccess.respond).not.toHaveBeenCalled();
  fireEvent.change(screen.getByLabelText("Название"), { target: { value: "Web test" } });
  fireEvent.change(screen.getByLabelText("Логин", { selector: "input" }), { target: { value: "demo" } });
  fireEvent.change(screen.getByLabelText("Пароль", { selector: "input" }), { target: { value: "fake" } });
  click("Создать");
  await flush();
  expect(browserAccess.respond).toHaveBeenCalledExactlyOnceWith("login", expect.any(String), null, false);
});

test("явно указанный аккаунт выбран заранее, но не отправляется до подтверждения", async () => {
  pending = { ...login, targeted: true };
  render(<App />);
  await flush();
  expect(screen.getByRole<HTMLInputElement>("radio").checked).toBe(true);
  expect(browserAccess.respond).not.toHaveBeenCalled();
  click("Разрешить заполнение");
  await flush();
  expect(browserAccess.respond).toHaveBeenCalledExactlyOnceWith("login", "opaque", null, false);
});

test("пустой результат поиска по сайту сообщается только с согласия", async () => {
  pending = { ...login, action: "entries", choices: [] };
  render(<App />);
  await flush();
  expect(browserAccess.respond).not.toHaveBeenCalled();
  click("Сообщить расширению");
  await flush();
  expect(browserAccess.respond).toHaveBeenCalledExactlyOnceWith("login", "[]", null, false);
});

test("первый запуск ведёт от пустого списка к проверке расширения без автоматической привязки", async () => {
  vi.spyOn(api, "listVaults").mockResolvedValueOnce([]);
  const enable = vi.spyOn(browserAccess, "enable").mockResolvedValue({ enabled: true, paired: 0, cleanup: false });
  const releases = vi.spyOn(api, "openUrl").mockResolvedValue(undefined);
  render(<App />);
  await screen.findByText("1 из 3 · Настройка Passmanager");
  click("Выбрать файл .kdbx");
  await screen.findByText(/2 из 3/);
  expect(enable).not.toHaveBeenCalled();
  expect(releases).not.toHaveBeenCalled();
  expect(browserAccess.respond).not.toHaveBeenCalled();
  fireEvent.click(await screen.findByRole("button", { name: "Включить доступ" }));
  await screen.findByText(/manifest.json/);
  expect(enable).toHaveBeenCalledExactlyOnceWith(true);
  click("Откройте релизы Passmanager");
  expect(releases).toHaveBeenCalledExactlyOnceWith("https://github.com/aistastudio/passmanager/releases");
  await publish(pairing);
  click("Просмотреть запрос");
  expect(screen.queryByText(/2 из 3/)).toBeNull();
  vi.mocked(browserAccess.status).mockResolvedValue({ enabled: true, paired: 1, cleanup: false });
  fireEvent.change(screen.getByLabelText("Код связывания"), { target: { value: "abcd21" } });
  click("Подтвердить связь");
  await screen.findByText(/3 из 3/);
  expect(screen.getByText(/Проверить автозаполнение/)).toBeTruthy();
  click("Готово");
  expect(localStorage.getItem("passmanager.firstRun.v1")).toBe("done");
  expect(JSON.stringify(localStorage)).not.toContain("abcd21");
  cleanup();
  render(<App />);
  await flush();
  expect(screen.queryByText(/3 из 3/)).toBeNull();
});

test("при обновлении мастер не открывается, инструкции доступны через настройки", async () => {
  render(<App />);
  await flush();
  expect(screen.queryByText(/из 3 ·/)).toBeNull();
  expect(browserAccess.status).not.toHaveBeenCalled();
  click("Настройки");
  await screen.findByText("Как подключить расширение");
  fireEvent.change(screen.getByLabelText("Язык"), { target: { value: "en" } });
  expect(screen.getByText("How to connect the extension")).toBeTruthy();
  expect(screen.getByText(/Load unpacked/)).toBeTruthy();
});

test("пропуск мастера при повторном открытии не меняет настройки связи", async () => {
  localStorage.setItem("passmanager.firstRun.v1", "browser");
  const enable = vi.spyOn(browserAccess, "enable");
  render(<App />);
  fireEvent.click(await screen.findByRole("button", { name: "Пропустить" }));
  expect(enable).not.toHaveBeenCalled();
  expect(localStorage.getItem("passmanager.firstRun.v1")).toBe("done");
  expect(screen.queryByText(/2 из 3/)).toBeNull();
});

test("после обновления обращение к связке ключей требует отдельного нажатия", async () => {
  const status = { enabled: true, paired: 0, cleanup: false, storageUnavailable: true };
  vi.mocked(browserAccess.status).mockResolvedValue(status);
  const retry = vi.spyOn(browserAccess, "retryPairings").mockResolvedValue({ ...status, paired: 1, storageUnavailable: false });
  render(<App />);
  await flush();
  click("Настройки");
  await screen.findByText("Повторить подключение");
  fireEvent.focus(window);
  await flush();
  expect(retry).not.toHaveBeenCalled();
  click("Повторить подключение");
  await screen.findByText("Связанных сеансов браузера: 1");
  expect(retry).toHaveBeenCalledTimes(1);
  expect(screen.queryByText("Повторить подключение")).toBeNull();
});
