// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import App from "./App";
import { api } from "./lib/api";
import { createMockApi } from "./lib/mock";
import type { VaultSyncStatus } from "./lib/types";

const vaultId = "vault-personal";
const entryId = "e-mail";
const status: VaultSyncStatus = {
  vaultId,
  remoteId: "remote",
  name: "Личное",
  revision: 1,
  localChanged: false,
  lastAction: "upToDate",
  lastError: null,
  lastWarning: null,
  conflictCopy: null,
  merge: null,
  remoteRevision: 1,
};
const update = { ...status, remoteRevision: 2 };
const click = (name: string | RegExp) => fireEvent.click(screen.getByRole("button", { name }));
const focusApp = () => fireEvent(window, new Event("focus"));
const search = (text: string) =>
  fireEvent.change(screen.getByLabelText("Поиск по всем открытым базам"), { target: { value: text } });
function pending<T>() {
  let finish!: (value: T) => void;
  const promise = new Promise<T>((resolve) => {
    finish = resolve;
  });
  return { promise, finish };
}

beforeEach(() => {
  vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));
  vi.spyOn(document, "hidden", "get").mockReturnValue(false);
  vi.spyOn(navigator, "onLine", "get").mockReturnValue(true);
  Object.assign(api, createMockApi());
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

test("предложение создать первую базу появляется только после загрузки пустого списка", async () => {
  const list = pending<Awaited<ReturnType<typeof api.listVaults>>>();
  vi.spyOn(api, "listVaults").mockReturnValueOnce(list.promise);
  render(<App />);
  expect(screen.queryByText("Добавьте первую базу")).toBeNull();
  await act(async () => list.finish([]));
  expect(screen.getByText("Добавьте первую базу")).toBeTruthy();
});

test("после простоя в другом окне открывается экран входа в выбранную вторую базу", async () => {
  vi.useFakeTimers();
  const idle = vi.spyOn(api, "idleLock");
  const biometric = vi.spyOn(api, "unlockVaultTouchId");
  vi.spyOn(api, "touchIdStatus").mockImplementation(async (id) => ({
    supported: true, available: true, enabled: id === "vault-work", reason: null, epoch: "0",
  }));
  render(<App />);
  await act(async () => {});
  click("Работа");
  fireEvent.change(screen.getByLabelText("Мастер-пароль"), { target: { value: "demo" } });
  click("Разблокировать");
  await act(async () => {});
  expect(screen.getByText("Прод-сервер")).toBeTruthy();
  fireEvent.blur(window);
  vi.setSystemTime(Date.now() + 600_001);
  focusApp();
  await act(async () => {});
  expect(idle).toHaveBeenCalledTimes(1);
  expect((await api.listVaults()).every((v) => v.locked)).toBe(true);
  expect(screen.getByRole("heading", { name: "Работа" })).toBeTruthy();
  expect(screen.getByRole("button", { name: "Разблокировать с Touch ID" })).toBeTruthy();
  expect(biometric).not.toHaveBeenCalled();
  expect(screen.queryByText("Прод-сервер")).toBeNull();
  expect((screen.getByLabelText("Мастер-пароль") as HTMLInputElement).value).toBe("");
  click("Личное");
  focusApp();
  await act(async () => {});
  expect(screen.getByRole("heading", { name: "Личное" })).toBeTruthy();
});

test("при автоблокировке из общего списка выбирается база открытой карточки", async () => {
  await api.unlockVault("vault-work", "demo");
  vi.useFakeTimers();
  render(<App />);
  await act(async () => {});
  click(/Прод-сервер/);
  await act(async () => {});
  expect(screen.getByRole("article")).toBeTruthy();
  await act(async () => vi.advanceTimersByTimeAsync(600_001));
  focusApp();
  await act(async () => {});
  expect(screen.queryByRole("article")).toBeNull();
  expect(screen.getByRole("heading", { name: "Работа" })).toBeTruthy();
});

test("повторная попытка автоблокировки сохраняет выбор, а удалённая база не восстанавливается", async () => {
  vi.useFakeTimers();
  vi.spyOn(api, "idleLock").mockRejectedValueOnce(new Error("Не удалось заблокировать"));
  render(<App />);
  await act(async () => {});
  click("Работа");
  await act(async () => vi.advanceTimersByTimeAsync(600_001));
  click("Повторить блокировку");
  await act(async () => {});
  expect(screen.getByRole("heading", { name: "Работа" })).toBeTruthy();
  fireEvent.change(screen.getByLabelText("Мастер-пароль"), { target: { value: "demo" } });
  click("Разблокировать");
  await act(async () => {});
  await api.removeVault("vault-work");
  await act(async () => vi.advanceTimersByTimeAsync(600_001));
  expect(screen.getByRole("heading", { name: "Личное" })).toBeTruthy();
  expect(screen.queryByText("Работа")).toBeNull();
});
async function openLinked() {
  vi.spyOn(api, "syncConfig").mockResolvedValue({
    serverUrl: "https://cloud.example",
    deviceId: "device",
    account: { userId: "user", email: "user@example.com" },
    vaults: [status],
  });
  const check = vi.spyOn(api, "syncCheckUpdates").mockResolvedValue([]);
  const read = vi.spyOn(api, "entryDetail");
  render(<App />);
  await screen.findByText("Почта");
  await waitFor(() => expect(check).toHaveBeenCalled());
  click(/Почта/);
  const panel = await screen.findByRole("article");
  panel.scrollTop = 117;
  return { check, read, panel };
}

test("возврат в окно и ошибка сети не добавляют строку над карточкой и не сбрасывают прокрутку", async () => {
  const { check, read, panel } = await openLinked();
  const request = pending<VaultSyncStatus[]>();
  check.mockReturnValueOnce(request.promise);
  const row = panel.parentElement!;
  const siblings = Array.from(row.parentElement!.children);
  focusApp();
  await screen.findByRole("button", { name: /Проверяем/ });
  expect(Array.from(row.parentElement!.children)).toEqual(siblings);
  expect(screen.getByRole("article")).toBe(panel);
  await act(async () => request.finish([status]));
  expect(screen.getByRole("article")).toBe(panel);
  check.mockRejectedValueOnce(new Error("offline"));
  focusApp();
  await screen.findByRole("button", { name: /Ошибка.*offline/ });
  expect(Array.from(row.parentElement!.children)).toEqual(siblings);
  expect(screen.getByRole("article").scrollTop).toBe(117);
  expect(read).toHaveBeenCalledTimes(1);
});

test("получение ревизии без изменения записи сохраняет узел, прокрутку и выбор, обновляет данные", async () => {
  const { check, read, panel } = await openLinked();
  const pendingPull = pending<VaultSyncStatus>();
  check.mockResolvedValueOnce([update]);
  const pull = vi.spyOn(api, "syncBackground").mockReturnValueOnce(pendingPull.promise);
  focusApp();
  await waitFor(() => expect(pull).toHaveBeenCalledTimes(1));
  expect(screen.getByRole("article")).toBe(panel);
  expect(panel.hasAttribute("inert")).toBe(true);
  const fresh = await createMockApi().entryDetail(vaultId, entryId);
  read.mockResolvedValueOnce({
    ...fresh,
    customFields: [{ key: "Label", value: "changed", protected: false }],
    notes: "Обновлено на другом устройстве",
  });
  await act(async () => pendingPull.finish({ ...update, lastAction: "pulled", revision: 2 }));
  expect(await within(panel).findByText("Обновлено на другом устройстве")).toBeTruthy();
  expect(screen.getByRole("article")).toBe(panel);
  expect(panel.scrollTop).toBe(117);
  expect(panel.hasAttribute("inert")).toBe(false);
  expect(read).toHaveBeenCalledTimes(2);
});

test("после фонового удаления записи не остаётся устаревших данных", async () => {
  const { check } = await openLinked();
  check.mockResolvedValueOnce([update]);
  vi.spyOn(api, "syncBackground").mockImplementation(async () => {
    await api.deleteEntry(vaultId, entryId);
    return { ...update, lastAction: "pulled", revision: 2 };
  });
  focusApp();
  await waitFor(() => expect(screen.queryByRole("article")).toBeNull());
  expect(screen.queryByText("egor@example.com")).toBeNull();
});

test("новый выбор в другой базе не заменяется запоздалым ответом", async () => {
  await api.unlockVault("vault-work", "demo");
  const { check, read } = await openLinked();
  check.mockResolvedValueOnce([update]);
  vi.spyOn(api, "syncBackground").mockResolvedValue({ ...update, lastAction: "pulled", revision: 2 });
  const late = pending<Awaited<ReturnType<typeof api.entryDetail>>>();
  read.mockReturnValueOnce(late.promise);
  focusApp();
  await waitFor(() => expect(read).toHaveBeenCalledTimes(2));
  click(/Прод-сервер/);
  await screen.findByRole("heading", { name: "Прод-сервер" });
  await act(async () => late.finish(await createMockApi().entryDetail(vaultId, entryId)));
  expect(screen.getByRole("heading", { name: "Прод-сервер" })).toBeTruthy();
});

test("избранное переживает блокировку, недавние очищаются, корзина исключается", async () => {
  const favorite = vi.spyOn(api, "setFavorite");
  const save = vi.spyOn(api, "saveVault");
  render(<App />);
  await screen.findByText("Почта");
  click(/Почта/);
  await screen.findByRole("article");
  click("Добавить в избранное");
  await waitFor(() => expect(save).toHaveBeenCalledWith(vaultId, false));
  expect(favorite).toHaveBeenCalledWith(vaultId, entryId, true);
  click("Избранное");
  expect(screen.getByText("Почта")).toBeTruthy();
  expect(screen.queryByText("GitHub")).toBeNull();
  click("Недавние");
  expect(screen.getByText("Почта")).toBeTruthy();
  click("Заблокировать все базы");
  await screen.findByText("Все базы заблокированы");
  fireEvent.click(screen.getByTitle("/Users/demo/Documents/Личное.kdbx"));
  fireEvent.change(screen.getByLabelText("Мастер-пароль"), { target: { value: "demo" } });
  click("Разблокировать");
  await screen.findByText("Почта");
  click("Недавние");
  expect(screen.getByText("Нет недавних записей")).toBeTruthy();
  click("Избранное");
  click(/Почта/);
  await screen.findByRole("article");
  click("Убрать из избранного");
  await screen.findByText("Нет избранных записей");
  expect(screen.queryByRole("article")).toBeNull();
});

test("быстрое копирование не запрашивает секреты в интерфейсе и учитывает таймер очистки", async () => {
  const copy = vi.spyOn(api, "copyEntryField").mockResolvedValue(undefined);
  const read = vi.spyOn(api, "entryDetail");
  render(<App />);
  await screen.findByText("Почта");
  search("octocat");
  fireEvent.click(await screen.findByRole("button", { name: /Быстрое копирование/ }));
  fireEvent.click(screen.getByRole("menuitem", { name: "Копировать пароль" }));
  await waitFor(() => expect(copy).toHaveBeenCalledWith(vaultId, "e-github", null, "password", 20, null));
  expect(read).not.toHaveBeenCalled();
  expect(document.body.textContent).not.toContain("hunter2");
});

test("из отчёта открывается именно просроченная запись, отчёт не загружает карточки", async () => {
  const read = vi.spyOn(api, "entryDetail");
  render(<App />);
  await screen.findByText("Почта");
  click("Проверка паролей");
  const open = await screen.findByRole("button", { name: /Открыть Госуслуги/ });
  expect(read).not.toHaveBeenCalled();
  fireEvent.click(open);
  await screen.findByRole("heading", { name: "Госуслуги" });
  expect(read).toHaveBeenCalledWith(vaultId, "e-gosuslugi");
});

test("клик по прежней строке во время получения другой версии не открывает старый доступ", async () => {
  const { check, read } = await openLinked();
  const pendingPull = pending<VaultSyncStatus>();
  check.mockResolvedValueOnce([update]);
  const pull = vi.spyOn(api, "syncBackground").mockReturnValueOnce(pendingPull.promise);
  focusApp();
  await waitFor(() => expect(pull).toHaveBeenCalled());
  click(/GitHub/);
  expect(read).toHaveBeenCalledTimes(1);
  await act(async () => pendingPull.finish({ ...update, lastAction: "pulled", revision: 2 }));
  expect(screen.getByRole("heading", { name: "Почта" })).toBeTruthy();
});

test("ручная синхронизация из диалога облака сохраняет карточку и прокрутку", async () => {
  const { panel } = await openLinked();
  vi.spyOn(api, "syncNow").mockResolvedValue({ ...update, lastAction: "pulled", revision: 2 });
  click("Облако");
  const dialog = await screen.findByRole("dialog");
  fireEvent.click(await within(dialog).findByRole("button", { name: "Синхронизировать" }));
  await waitFor(() => expect(api.syncNow).toHaveBeenCalledWith(vaultId));
  await act(async () => {});
  fireEvent.click(within(dialog).getByText("Закрыть"));
  expect(screen.getByRole("article")).toBe(panel);
  expect(panel.scrollTop).toBe(117);
});

test("отложенный ответ копирования после блокировки не возвращает предыдущую историю", async () => {
  const delayed = pending<void>();
  vi.spyOn(api, "copyEntryField").mockReturnValueOnce(delayed.promise);
  render(<App />);
  await screen.findByText("Почта");
  search("octocat");
  fireEvent.click(await screen.findByRole("button", { name: /Быстрое копирование/ }));
  fireEvent.click(screen.getByRole("menuitem", { name: "Копировать пароль" }));
  click("Заблокировать все базы");
  await screen.findByText("Все базы заблокированы");
  await act(async () => delayed.finish());
  fireEvent.click(screen.getByTitle("/Users/demo/Documents/Личное.kdbx"));
  fireEvent.change(screen.getByLabelText("Мастер-пароль"), { target: { value: "demo" } });
  click("Разблокировать");
  await screen.findByText("Почта");
  click("Недавние");
  expect(screen.getByText("Нет недавних записей")).toBeTruthy();
});

test("стрелки клавиатуры не зацикливаются на первых двух недавних записях", async () => {
  render(<App />);
  await screen.findByText("Почта");
  for (const name of ["Почта", "GitHub", "Госуслуги"]) {
    click(new RegExp(name));
    await screen.findByRole("heading", { name });
  }
  click("Недавние");
  click(/Госуслуги/);
  await screen.findByRole("article");
  fireEvent.keyDown(screen.getByRole("button", { name: /Госуслуги/ }), { key: "ArrowDown" });
  await screen.findByRole("heading", { name: "GitHub" });
  fireEvent.keyDown(screen.getByRole("button", { name: /GitHub/ }), { key: "ArrowDown" });
  await screen.findByRole("heading", { name: "Почта" });
});

test("после сбоя чтения истории избранного нельзя восстановить версию по старому индексу", async () => {
  render(<App />);
  await screen.findByText("Почта");
  click(/Т-Банк/);
  await screen.findByText("История изменений (1)");
  vi.spyOn(api, "entryDetail").mockRejectedValueOnce(new Error("сбой"));
  click("Добавить в избранное");
  await screen.findByText("Не удалось обновить историю записи");
  expect(screen.queryByText(/История изменений/)).toBeNull();
});

test("блокировка другой базы не оставляет удалённую запись в старом снимке", async () => {
  await api.unlockVault("vault-work", "demo");
  const { check } = await openLinked();
  click(/^Работа/);
  const result = pending<Awaited<ReturnType<typeof api.vaultSnapshot>>>();
  const load = vi.spyOn(api, "vaultSnapshot").mockReturnValueOnce(result.promise);
  check.mockResolvedValueOnce([update]);
  vi.spyOn(api, "syncBackground").mockImplementation(async () => {
    await api.deleteEntry(vaultId, entryId);
    return { ...update, lastAction: "pulled", revision: 2 };
  });
  focusApp();
  await waitFor(() => expect(load).toHaveBeenCalledWith(vaultId));
  click("Заблокировать");
  await screen.findByLabelText("Мастер-пароль");
  const actual = await api.vaultSnapshot(vaultId);
  await act(async () => result.finish(actual));
  click(/^Все базы/);
  await screen.findByText("GitHub");
  expect(screen.queryByText("Почта")).toBeNull();
});

test("при частичной ошибке общей синхронизации не показывает данные уже заблокированной базы", async () => {
  await openLinked();
  vi.spyOn(api, "syncAll").mockImplementation(async () => {
    await api.lockVault(vaultId);
    return [{ ...status, lastAction: null, lastError: "Ошибка сохранения настроек" }];
  });
  click("Облако");
  click("Синхронизировать все");
  await waitFor(() => expect(screen.queryByRole("article", { hidden: true })).toBeNull());
  fireEvent.click(within(screen.getByRole("dialog")).getByText("Закрыть"));
  expect(screen.queryByText("egor@example.com")).toBeNull();
  expect(screen.getByText("Нет открытых баз")).toBeTruthy();
});

test("при смене версии не показывается новый код под предыдущим пользователем", async () => {
  const { check } = await openLinked();
  const code = pending<{ code: string; remaining: number; period: number }>();
  const otp = vi.spyOn(api, "totpCode").mockReturnValueOnce(code.promise);
  click(/GitHub/);
  await waitFor(() => expect(otp).toHaveBeenCalled());
  const pendingPull = pending<VaultSyncStatus>();
  check.mockResolvedValueOnce([update]);
  const pull = vi.spyOn(api, "syncBackground").mockReturnValueOnce(pendingPull.promise);
  focusApp();
  await waitFor(() => expect(pull).toHaveBeenCalled());
  await act(async () => code.finish({ code: "987654", remaining: 16, period: 30 }));
  expect(screen.queryByText("987 654")).toBeNull();
  expect(screen.getByText("TOTP", { selector: "dt" })).toBeTruthy();
  await act(async () => pendingPull.finish({ ...update, lastAction: "pulled", revision: 2 }));
  expect(otp.mock.calls.length).toBeGreaterThan(1);
});

test("после удаления звезды на другом устройстве исчезает и открытая карточка в избранном", async () => {
  await api.setFavorite(vaultId, entryId, true);
  await api.saveVault(vaultId, false);
  const { check } = await openLinked();
  click("Избранное");
  click(/Почта/);
  await screen.findByRole("article");
  check.mockResolvedValueOnce([update]);
  vi.spyOn(api, "syncBackground").mockImplementation(async () => {
    await api.setFavorite(vaultId, entryId, false);
    return { ...update, lastAction: "pulled", revision: 2 };
  });
  focusApp();
  await screen.findByText("Нет избранных записей");
  expect(screen.queryByRole("article")).toBeNull();
});

test("завершение блокировки первой базы не сбрасывает новый выбор во второй", async () => {
  await api.unlockVault("vault-work", "demo");
  const lock = api.lockVault;
  const delayed = pending<void>();
  vi.spyOn(api, "lockVault").mockImplementation(async (id) => {
    await delayed.promise;
    return lock(id);
  });
  render(<App />);
  await screen.findByText("Почта");
  click(/Почта/);
  await screen.findByRole("article");
  fireEvent.keyDown(window, { key: "l", ctrlKey: true });
  expect(api.lockVault).toHaveBeenCalled();
  click(/Прод-сервер/);
  await screen.findByRole("heading", { name: "Прод-сервер" });
  await act(async () => delayed.finish());
  expect(screen.getByRole("heading", { name: "Прод-сервер" })).toBeTruthy();
});
