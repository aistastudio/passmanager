// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import App from "./App";
import { api } from "./lib/api";
import { createMockApi } from "./lib/mock";
import type { TouchIdStatus, VaultSnapshot } from "./lib/types";

const personal = "vault-personal";
const work = "vault-work";
const ready: TouchIdStatus = { supported: true, available: true, enabled: true, reason: null, epoch: "epoch-1" };
const disabled = { ...ready, enabled: false };
const revoked = { ...ready, available: false, reason: "Отпечатки изменились" };
const click = (name: string | RegExp) => fireEvent.click(screen.getByRole("button", { name }));
const change = (name: string, value: string) => fireEvent.change(screen.getByLabelText(name), { target: { value } });
const flush = () => act(async () => {});
const touchIdButton = "Разблокировать с Touch ID";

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
  Object.assign(api, createMockApi());
});
afterEach(() => {
  cleanup();
  localStorage.clear();
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

async function openWork() {
  render(<App />);
  await screen.findByText("Почта");
  fireEvent.click(screen.getByTitle("/Users/demo/Documents/Работа.kdbx"));
  await flush();
}

test("на неподдерживаемой системе доступны обычный пароль и прежние настройки", async () => {
  const biometric = vi.spyOn(api, "unlockVaultTouchId");
  await openWork();
  expect(screen.queryByRole("button", { name: touchIdButton })).toBeNull();
  click("Настройки");
  await flush();
  expect(screen.queryByRole("heading", { name: "Touch ID" })).toBeNull();
  click("Отмена");
  change("Мастер-пароль", "demo");
  click("Разблокировать");
  await screen.findByText("Прод-сервер");
  expect(biometric).not.toHaveBeenCalled();
});

test("состояние читается только для выбранной закрытой базы, запрос Touch ID начинается лишь по кнопке", async () => {
  const status = vi.spyOn(api, "touchIdStatus").mockImplementation(async (id) => id === work ? ready : disabled);
  const passwordUnlock = api.unlockVault;
  const manual = vi.spyOn(api, "unlockVault");
  const biometric = vi.spyOn(api, "unlockVaultTouchId").mockImplementation((id) => passwordUnlock(id, "demo"));
  await openWork();
  await screen.findByRole("button", { name: touchIdButton });
  expect(status.mock.calls.every(([id]) => id === work)).toBe(true);
  expect(biometric).not.toHaveBeenCalled();
  const calls = status.mock.calls.length;
  fireEvent.focus(window);
  await flush();
  expect(status.mock.calls.length).toBe(calls + 1);
  expect(biometric).not.toHaveBeenCalled();
  expect(screen.getByLabelText("Мастер-пароль")).toBeTruthy();
  click(touchIdButton);
  await screen.findByText("Прод-сервер");
  expect(biometric).toHaveBeenCalledExactlyOnceWith(work, ready.epoch);
  expect(manual).not.toHaveBeenCalled();
});

test.each([
  ["touch_id_cancelled", "Запрос Touch ID отменён", ready],
  ["touch_id_unavailable", "Touch ID недоступен", { ...ready, available: false }],
  ["touch_id_invalidated", "Привязка Touch ID недействительна", revoked],
  ["touch_id_failed", "Не удалось выполнить проверку Touch ID", ready],
  ["wrong_password", "Пароль базы изменился", revoked],
] as const)("после %s можно открыть базу вручную без повторного системного запроса", async (code, message, nextStatus) => {
  let status = ready;
  vi.spyOn(api, "touchIdStatus").mockImplementation(async () => status);
  const biometric = vi.spyOn(api, "unlockVaultTouchId").mockImplementation(async () => {
    status = nextStatus;
    throw { code, message };
  });
  await openWork();
  click(touchIdButton);
  const alert = await screen.findByRole("alert");
  expect(alert.textContent).toContain(message);
  expect(alert.textContent).toContain("Введите мастер-пароль");
  if (code === "touch_id_invalidated" || code === "wrong_password") {
    expect(alert.textContent).toContain("настройте Touch ID заново");
  }
  expect(!!screen.queryByRole("button", { name: touchIdButton })).toBe(nextStatus.available);
  fireEvent.focus(window);
  await flush();
  expect(biometric).toHaveBeenCalledTimes(1);
  change("Мастер-пароль", "demo");
  click("Разблокировать");
  await screen.findByText("Прод-сервер");
  expect(biometric).toHaveBeenCalledTimes(1);
});

test("после обычной разблокировки для включения нужен только отпечаток", async () => {
  const status = vi.spyOn(api, "touchIdStatus").mockResolvedValue(disabled);
  const enable = vi.spyOn(api, "enableTouchId").mockImplementation(async () => {
    status.mockResolvedValue(ready);
  });
  const manual = vi.spyOn(api, "unlockVault");
  await openWork();
  change("Мастер-пароль", "demo");
  click("Разблокировать");
  await screen.findByText("Прод-сервер");
  click("Настройки");
  fireEvent.click(await screen.findByRole("button", { name: "Включить Touch ID для Работа" }));
  await screen.findByRole("button", { name: "Отключить Touch ID для Работа" });
  expect(screen.queryByLabelText("Подтвердите мастер-пароль")).toBeNull();
  expect(manual).toHaveBeenCalledExactlyOnceWith(work, "demo");
  expect(enable).toHaveBeenCalledExactlyOnceWith(work, undefined, ready.epoch);
});

test("для закрытой базы мастер-пароль вводится в настройках без открытия базы", async () => {
  const statuses = new Map<string, TouchIdStatus>([[personal, disabled], [work, revoked]]);
  vi.spyOn(api, "touchIdStatus").mockImplementation(async (id) => statuses.get(id)!);
  const enable = vi.spyOn(api, "enableTouchId").mockImplementation(async (id, password) => {
    if (password !== "master-confirmation") throw { code: "wrong_password", message: "Неверный пароль" };
    statuses.set(id, ready);
  });
  const disable = vi.spyOn(api, "disableTouchId").mockImplementation(async (id) => {
    statuses.set(id, disabled);
  });
  await openWork();
  expect(screen.queryByRole("button", { name: touchIdButton })).toBeNull();
  click("Настройки");
  await screen.findByRole("heading", { name: "Touch ID" });
  click("Отключить Touch ID для Работа");
  const workEnable = await screen.findByRole("button", { name: "Включить Touch ID для Работа" });
  expect((workEnable as HTMLButtonElement).disabled).toBe(false);
  expect(disable).toHaveBeenCalledExactlyOnceWith(work);
  click("Включить Touch ID для Работа");
  const input = screen.getByLabelText("Подтвердите мастер-пароль") as HTMLInputElement;
  expect(input.type).toBe("password");
  expect((screen.getByRole("button", { name: "Подтвердить и включить" }) as HTMLButtonElement).disabled).toBe(true);
  expect(enable).not.toHaveBeenCalled();
  change("Подтвердите мастер-пароль", "temporary-password");
  fireEvent.blur(window);
  expect(input.value).toBe("");
  change("Подтвердите мастер-пароль", "cancelled-password");
  click("Отмена включения");
  expect(enable).not.toHaveBeenCalled();
  click("Включить Touch ID для Работа");
  change("Подтвердите мастер-пароль", "wrong-master");
  click("Подтвердить и включить");
  await screen.findByText("Неверный пароль");
  expect((screen.getByLabelText("Подтвердите мастер-пароль") as HTMLInputElement).value).toBe("");
  change("Подтвердите мастер-пароль", "master-confirmation");
  click("Подтвердить и включить");
  await screen.findByRole("button", { name: "Отключить Touch ID для Работа" });
  expect(enable.mock.calls).toEqual([[work, "wrong-master", ready.epoch], [work, "master-confirmation", ready.epoch]]);
  expect(screen.queryByDisplayValue("master-confirmation")).toBeNull();
  click("Применить");
  expect(JSON.stringify(localStorage)).not.toContain("master-confirmation");
  expect(JSON.stringify(localStorage)).not.toContain("touchId");
  expect((await api.listVaults()).find((v) => v.id === work)?.locked).toBe(true);
  await screen.findByRole("button", { name: touchIdButton });
  click("Настройки");
  fireEvent.click(await screen.findByRole("button", { name: "Отключить Touch ID для Работа" }));
  await screen.findByRole("button", { name: "Включить Touch ID для Работа" });
  click("Отмена");
  expect(screen.queryByRole("button", { name: touchIdButton })).toBeNull();
});

test("переход к созданию базы очищает подтверждение Touch ID и не переносит пароль", async () => {
  vi.spyOn(api, "touchIdStatus").mockResolvedValue(disabled);
  const enable = vi.spyOn(api, "enableTouchId");
  await openWork();
  click("Настройки");
  fireEvent.click(await screen.findByRole("button", { name: "Включить Touch ID для Работа" }));
  change("Подтвердите мастер-пароль", "temporary-password");
  click("Создать базу с мастер-паролем");
  const form = within(screen.getByRole("dialog", { name: "Новая база" }));
  expect((form.getByLabelText("Мастер-пароль") as HTMLInputElement).value).toBe("");
  click("Отмена");
  await screen.findByRole("heading", { name: "Touch ID" });
  expect(screen.queryByLabelText("Подтвердите мастер-пароль")).toBeNull();
  expect(enable).not.toHaveBeenCalled();
});

test("поздний статус другой базы не показывает её Touch ID на текущей панели", async () => {
  await api.lockAllVaults();
  const late = pending<TouchIdStatus>();
  vi.spyOn(api, "touchIdStatus").mockImplementation((id) => id === personal ? late.promise : Promise.resolve(disabled));
  render(<App />);
  await screen.findByLabelText("Мастер-пароль");
  click(/^Работа$/);
  await flush();
  await act(async () => late.finish(ready));
  expect(screen.queryByRole("button", { name: touchIdButton })).toBeNull();
});

test("таймер блокировки отменяет биометрию, не раскрывает запоздалый снимок и сохраняет восстановленный черновик", async () => {
  vi.useFakeTimers();
  let epoch = 0;
  vi.spyOn(api, "touchIdStatus").mockImplementation(async () => ({ ...ready, epoch: String(epoch) }));
  const passwordUnlock = api.unlockVault;
  const late = pending<VaultSnapshot>();
  const biometric = vi.spyOn(api, "unlockVaultTouchId")
    .mockReturnValueOnce(late.promise)
    .mockImplementation((id) => passwordUnlock(id, "demo"));
  const cancel = vi.spyOn(api, "cancelTouchId").mockImplementation(async () => { epoch++; });
  const idleLock = api.idleLock;
  const lock = vi.spyOn(api, "idleLock").mockImplementation(async (...args) => {
    const result = await idleLock(...args);
    epoch++;
    return result;
  });
  render(<App />);
  await flush();
  click(/Почта/);
  await flush();
  click("Изменить");
  change("Пароль", "encrypted-touch-id-draft");
  await act(async () => vi.advanceTimersByTimeAsync(600001));
  expect(screen.queryByDisplayValue("encrypted-touch-id-draft")).toBeNull();
  await flush();
  click(touchIdButton);
  const waiting = screen.getByRole("button", { name: "Ожидаем Touch ID…" });
  fireEvent.click(waiting);
  expect(biometric).toHaveBeenCalledTimes(1);
  await act(async () => vi.advanceTimersByTimeAsync(600001));
  expect(cancel).toHaveBeenCalledTimes(1);
  expect(screen.getByText("Блокировка баз…")).toBeTruthy();
  expect(screen.queryByText("Почта")).toBeNull();
  expect(screen.queryByDisplayValue("encrypted-touch-id-draft")).toBeNull();
  await act(async () => late.finish(await passwordUnlock(personal, "demo")));
  expect(lock).toHaveBeenCalledTimes(2);
  expect(lock.mock.calls[1][0]).toBe(personal);
  expect(lock.mock.calls[1][1]).toContain("encrypted-touch-id-draft");
  expect((await api.listVaults()).every((vault) => vault.locked)).toBe(true);
  expect(screen.queryByDisplayValue("encrypted-touch-id-draft")).toBeNull();
  click(touchIdButton);
  await flush();
  const restored = within(screen.getByRole("dialog")).getByDisplayValue("encrypted-touch-id-draft");
  expect(restored.getAttribute("type")).toBe("password");
  expect(biometric.mock.calls).toEqual([[personal, "1"], [personal, "3"]]);
});

test("таймер блокировки отменяет включение Touch ID и скрывает пароль настроек", async () => {
  await api.lockAllVaults();
  vi.useFakeTimers();
  vi.spyOn(api, "touchIdStatus").mockResolvedValue(disabled);
  const late = pending<void>();
  const enable = vi.spyOn(api, "enableTouchId").mockReturnValue(late.promise);
  const cancel = vi.spyOn(api, "cancelTouchId");
  const lock = vi.spyOn(api, "idleLock");
  render(<App />);
  await flush();
  click("Настройки");
  await flush();
  click("Включить Touch ID для Работа");
  change("Подтвердите мастер-пароль", "password-for-touch-id");
  click("Подтвердить и включить");
  expect(enable).toHaveBeenCalledExactlyOnceWith(work, "password-for-touch-id", ready.epoch);
  expect(screen.queryByDisplayValue("password-for-touch-id")).toBeNull();
  await act(async () => vi.advanceTimersByTimeAsync(600001));
  expect(cancel).toHaveBeenCalledTimes(1);
  expect(lock).toHaveBeenCalledTimes(1);
  expect(screen.queryByRole("dialog")).toBeNull();
  await act(async () => late.finish());
  expect(screen.queryByDisplayValue("password-for-touch-id")).toBeNull();
  expect(screen.queryByRole("dialog")).toBeNull();
  expect((await api.listVaults()).every((vault) => vault.locked)).toBe(true);
});

test("при отсутствующем файле биометрия доступна для зашифрованного черновика", async () => {
  const list = api.listVaults;
  vi.spyOn(api, "listVaults").mockImplementation(async () =>
    (await list()).map((vault) => vault.id === work ? { ...vault, missing: true, dirty: true } : vault),
  );
  const status = vi.spyOn(api, "touchIdStatus").mockResolvedValue(ready);
  const request = vi.spyOn(api, "unlockVaultTouchId").mockRejectedValue({
    code: "touch_id_cancelled", message: "Запрос Touch ID отменён",
  });
  await openWork();
  expect(screen.getByText(/Есть зашифрованный черновик/)).toBeTruthy();
  click(touchIdButton);
  await screen.findByText(/Запрос Touch ID отменён/);
  expect(request).toHaveBeenCalledExactlyOnceWith(work, ready.epoch);
  status.mockResolvedValue(disabled);
  click("Настройки");
  await screen.findByText(/Откройте черновик и сохраните базу/);
  expect((screen.getByRole("button", { name: "Включить Touch ID для Работа" }) as HTMLButtonElement).disabled).toBe(true);
});

test("одинаковые имена в настройках различаются путями, удаление предупреждает об отключении Touch ID", async () => {
  await api.addVault("/other/Работа.kdbx");
  vi.spyOn(api, "touchIdStatus").mockResolvedValue(ready);
  render(<App />);
  await screen.findByText("Почта");
  click("Настройки");
  const settings = await screen.findByRole("dialog", { name: "Настройки" });
  const firstPath = "/Users/demo/Documents/Работа.kdbx";
  const secondPath = "/other/Работа.kdbx";
  await within(settings).findByRole("button", { name: `Отключить Touch ID для Работа (${firstPath})` });
  expect(within(settings).getByRole("button", { name: `Отключить Touch ID для Работа (${secondPath})` })).toBeTruthy();
  expect(within(settings).getByText(firstPath)).toBeTruthy();
  expect(within(settings).getByText(secondPath)).toBeTruthy();
  click("Отмена");
  fireEvent.click(screen.getByTitle(firstPath));
  await screen.findByRole("button", { name: touchIdButton });
  click("Убрать из списка");
  expect(within(screen.getByRole("dialog")).getByText(/Если для базы включён Touch ID, он отключится/)).toBeTruthy();
});
