// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import App from "./App";
import { api } from "./lib/api";
import { createMockApi } from "./lib/mock";
import { CloudDialog } from "./components/CloudDialog";
import { ToastProvider } from "./components/ui/Toast";
import type { SyncConfigInfo, VaultSyncStatus } from "./lib/types";

beforeEach(() => {
  vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));
  Object.assign(api, createMockApi());
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

const click = (name: string | RegExp) => fireEvent.click(screen.getByRole("button", { name }));
const change = (name: string, value: string) => fireEvent.change(screen.getByLabelText(name), { target: { value } });
const flush = () =>
  act(async () => {
    await Promise.resolve();
  });

test("switching vaults removes the other vault's card", async () => {
  render(<App />);
  await screen.findByText("Почта");
  click(/Почта/);
  await screen.findByRole("article");
  click(/^Личное/);
  expect(screen.queryByRole("article")).toBeNull();
  click(/Почта/);
  await screen.findByRole("article");
  click(/^Работа$/);
  change("Мастер-пароль", "demo");
  click("Разблокировать");
  await screen.findByText("Прод-сервер");
  expect(screen.queryByRole("article")).toBeNull();
});

test("idle lock unmounts revealed secrets even with dirty edits, then restores the form", async () => {
  vi.useFakeTimers();
  render(<App />);
  await flush();
  click(/Почта/);
  await flush();
  click("Изменить");
  change("Название", "Pending");
  fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Сохранить" }));
  await flush();
  click("Изменить");
  change("Пароль", "test-draft");
  click("Показать пароль");
  expect(screen.getByDisplayValue("test-draft").getAttribute("type")).toBe("text");
  await act(async () => {
    await vi.advanceTimersByTimeAsync(600001);
  });
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(screen.queryByDisplayValue("test-draft")).toBeNull();
  change("Мастер-пароль", "demo");
  click("Разблокировать");
  await flush();
  expect(screen.getByDisplayValue("test-draft").getAttribute("type")).toBe("password");
});

test("TOTP generation does not touch wallet seed phrases", async () => {
  render(<App />);
  await screen.findByText("Почта");
  click(/^Личное/);
  click("Новая");
  click("Сгенерировать секрет TOTP");
  await flush();
  expect((screen.getByLabelText("TOTP") as HTMLInputElement).value).toMatch(/^[A-Z2-7]{32}$/);
  fireEvent.click(screen.getByRole("radio", { name: /Кошелёк/ }));
  expect((screen.getByLabelText("Seed-фраза") as HTMLInputElement).value).toBe("");
});

test("cloud history survives account refresh and skipped or failed sync is never success", async () => {
  const link: VaultSyncStatus = {
    vaultId: "local",
    remoteId: "remote",
    name: "A",
    revision: 1,
    localChanged: false,
    lastAction: "upToDate",
    lastError: null,
    lastWarning: null,
    conflictCopy: null,
    merge: null,
  };
  const config: SyncConfigInfo = {
    serverUrl: "https://example.com",
    account: { userId: "1", email: "a@example.com" },
    deviceId: "device",
    vaults: [link],
  };
  vi.spyOn(api, "syncRevisions").mockResolvedValue([
    { revision: 1, createdAt: new Date().toISOString(), size: 123, deviceId: "A", sha256: "test", restoredFrom: null },
  ]);
  vi.spyOn(api, "syncAll").mockResolvedValue([
    { ...link, lastError: "failed" },
    { ...link, lastAction: "skipped" },
    { ...link, lastAction: "keptBoth" },
  ]);
  const ui = () => (
    <ToastProvider>
      <CloudDialog open onChanged={async () => {}} vaults={[]} config={structuredClone(config)} onClose={() => {}} />
    </ToastProvider>
  );
  const view = render(ui());
  click(/История ревизий/);
  await screen.findByText("#1");
  view.rerender(ui());
  expect(screen.getByText("#1")).toBeTruthy();
  click("Синхронизировать все");
  await screen.findByText("Синхронизировано баз — 0 из 3");
});

test("a fresh device can download without selecting a local vault", async () => {
  vi.spyOn(api, "syncRemoteVaults").mockResolvedValue([{ id: "r", name: "Remote", revision: 1, size: 42 }]);
  const download = vi.spyOn(api, "syncDownload");
  render(
    <ToastProvider>
      <CloudDialog
        open
        onChanged={async () => {}}
        vaults={[]}
        config={{
          serverUrl: "https://example.com",
          account: { userId: "1", email: "a@example.com" },
          deviceId: "device",
          vaults: [],
        }}
        onClose={() => {}}
      />
    </ToastProvider>,
  );
  fireEvent.click(await screen.findByText("Скачать в новый файл"));
  await flush();
  expect(download).toHaveBeenCalledWith("r", "Remote.kdbx");
  expect(screen.queryByText("Заменить файл…")).toBeNull();
});

test("editing only the title preserves protected metadata and unconventional PINs", async () => {
  const entry = await api.entryDetail("vault-personal", "e-mail");
  const fields = [
    { key: "Phone", value: " +7 001  ", protected: true },
    { key: "PIN", value: "00-2A", protected: true },
  ];
  vi.spyOn(api, "entryDetail").mockResolvedValue({ ...entry, customFields: fields });
  const update = vi.spyOn(api, "updateEntry");
  render(<App />);
  await screen.findByText("Почта");
  click(/Почта/);
  await screen.findByRole("article");
  click("Изменить");
  change("Название", "New title");
  fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Сохранить" }));
  await flush();
  expect(update.mock.calls[0][2].customFields).toEqual(expect.arrayContaining(fields));
});

test.each([true, false])("first deletion uses recycle policy even before a bin exists (%s)", async (enabled) => {
  const snapshot = await api.vaultSnapshot("vault-personal");
  vi.spyOn(api, "vaultSnapshot").mockResolvedValue({ ...snapshot, recycleBinId: null, recycleBinEnabled: enabled });
  render(<App />);
  await screen.findByText("Почта");
  click(/Почта/);
  await screen.findByRole("article");
  click("Удалить запись");
  expect(screen.getByRole("button", { name: enabled ? "В корзину" : "Удалить навсегда" })).toBeTruthy();
});

test("global search ignores late responses and saves the owner's vault", async () => {
  vi.useFakeTimers();
  const old = await api.searchEntries("GitHub");
  let release!: (v: typeof old) => void;
  vi.spyOn(api, "searchEntries").mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        release = resolve;
      }),
  );
  const save = vi.spyOn(api, "saveVault");
  render(<App />);
  await flush();
  click(/^Работа$/);
  change("Мастер-пароль", "demo");
  click("Разблокировать");
  await flush();
  const search = "Поиск по всем открытым базам";
  change(search, "GitHub");
  await act(async () => {
    await vi.advanceTimersByTimeAsync(200);
  });
  change(search, "Почта");
  await act(async () => {
    await vi.advanceTimersByTimeAsync(200);
  });
  await act(async () => release(old));
  expect(screen.queryByText("GitHub")).toBeNull();
  click(/Почта/);
  await flush();
  fireEvent.keyDown(window, { key: "s", metaKey: true });
  await flush();
  expect(save).toHaveBeenCalledWith("vault-personal", false);
});

test("focus after sleep locks before the first activity can reset the deadline", async () => {
  vi.useFakeTimers();
  const lock = vi.spyOn(api, "idleLock");
  render(<App />);
  await flush();
  vi.setSystemTime(Date.now() + 610000);
  fireEvent.focus(window);
  await flush();
  expect(lock).toHaveBeenCalledTimes(1);
  expect(screen.queryByText("Почта")).toBeNull();
});

test("the standalone TOTP secret is masked and expires even without an unlocked vault", async () => {
  vi.useFakeTimers();
  render(<App />);
  await flush();
  click("Заблокировать все базы");
  await flush();
  click("TOTP");
  change("Секрет или ссылка", "JBSWY3DPEHPK3PXP");
  expect(screen.getByLabelText("Секрет или ссылка").getAttribute("type")).toBe("password");
  vi.setSystemTime(Date.now() + 610000);
  fireEvent.focus(window);
  await flush();
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(screen.queryByDisplayValue("JBSWY3DPEHPK3PXP")).toBeNull();
});
