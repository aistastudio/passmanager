// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import App from "./App";
import { api } from "./lib/api";
import { createMockApi } from "./lib/mock";
import type { EntryDetail, VaultInfo, VaultSyncStatus } from "./lib/types";

const native = vi.hoisted(() => ({ close: undefined as (() => void) | undefined }));
vi.mock("@tauri-apps/api/event", () => ({
  listen: async (name: string, handler: () => void) => {
    if (name === "close-requested") native.close = handler;
    return () => {};
  },
}));
vi.mock("@tauri-apps/api/webview", () => ({ getCurrentWebview: () => ({ onDragDropEvent: async () => () => {} }) }));
vi.mock("./lib/api", async (original) => ({ ...(await original<typeof import("./lib/api")>()), isMock: false }));

beforeEach(() => {
  vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));
  localStorage.clear();
  native.close = undefined;
  Object.assign(api, createMockApi());
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

const click = (name: string | RegExp) => fireEvent.click(screen.getByRole("button", { name }));
const dialog = () => screen.getByRole("dialog");
const change = (name: string, value: string) =>
  fireEvent.change(within(dialog()).getByLabelText(name, { selector: "input,textarea,select" }), { target: { value } });
const flush = () =>
  act(async () => {
    await Promise.resolve();
  });
async function openMail() {
  render(<App />);
  await screen.findByText("Почта");
  click(/Почта/);
  await screen.findByRole("article");
  click("Изменить");
  await screen.findByDisplayValue("Почта");
}
function escape() {
  fireEvent.keyDown(document, { key: "Escape" });
}

test.each(["escape", "cross", "backdrop", "cancel"])("dirty form is preserved when closed via %s", async (method) => {
  await openMail();
  change("Название", "Ещё не сохранено");
  if (method === "escape") escape();
  else if (method === "cross") click("Закрыть");
  else if (method === "backdrop") fireEvent.mouseDown(dialog().parentElement!);
  else click("Отмена");
  expect(screen.getByDisplayValue("Ещё не сохранено")).toBeTruthy();
  click("Продолжить редактирование");
  expect(screen.getByDisplayValue("Ещё не сохранено")).toBeTruthy();
  escape();
  click("Отбросить");
  expect(screen.queryByRole("dialog")).toBeNull();
  expect((await api.entryDetail("vault-personal", "e-mail")).title).toBe("Почта");
});

test("unchanged form closes immediately and editing focus stays in the field", async () => {
  await openMail();
  const name = screen.getByLabelText("Название");
  name.focus();
  change("Название", "Почта 2");
  expect(document.activeElement).toBe(name);
  change("Название", "Почта");
  escape();
  expect(screen.queryByRole("dialog")).toBeNull();
});

test("native close requests confirmation for a dirty editor even on a clean vault", async () => {
  const quit = vi.spyOn(api, "quit");
  await openMail();
  change("Пароль", "draft-only-password");
  expect((await api.listVaults()).some((item) => item.dirty)).toBe(false);
  await act(async () => native.close?.());
  expect(screen.getByRole("dialog", { name: "Закрыть приложение?" })).toBeTruthy();
  expect(quit).not.toHaveBeenCalled();
  escape();
  expect(screen.queryByRole("dialog", { name: "Закрыть приложение?" })).toBeNull();
  expect(screen.getByDisplayValue("draft-only-password")).toBeTruthy();
  await act(async () => native.close?.());
  click("Закрыть без сохранения");
  await flush();
  expect(quit).toHaveBeenCalledOnce();
});

test("saving edited entries writes KDBX before syncing, and failures retain dirty changes", async () => {
  const linked: VaultSyncStatus = {
    vaultId: "vault-personal",
    remoteId: "remote",
    name: "Личное",
    revision: 1,
    localChanged: false,
    lastAction: "upToDate",
    lastError: null,
    lastWarning: null,
    conflictCopy: null,
    merge: null,
  };
  vi.spyOn(api, "syncConfig").mockResolvedValue({
    serverUrl: "https://example.com",
    account: { userId: "user", email: "test@example.com" },
    deviceId: "device",
    vaults: [linked],
  });
  const sync = vi.spyOn(api, "syncNow").mockResolvedValue(linked);
  const realSave = api.saveVault;
  const save = vi.spyOn(api, "saveVault").mockRejectedValueOnce(new Error("Тестовая ошибка записи"));
  await openMail();
  change("Название", "Почта 2");
  fireEvent.click(within(dialog()).getByRole("button", { name: "Сохранить" }));
  await flush();
  expect(save).toHaveBeenCalledWith("vault-personal", false);
  expect(sync).not.toHaveBeenCalled();
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(screen.getByText(/Изменения остаются в памяти/)).toBeTruthy();
  expect((await api.listVaults()).find((item) => item.id === "vault-personal")?.dirty).toBe(true);
  expect((await api.entryDetail("vault-personal", "e-mail")).title).toBe("Почта 2");
  save.mockImplementation(realSave);
  click("Сохранить");
  await flush();
  expect((await api.listVaults()).find((item) => item.id === "vault-personal")?.dirty).toBe(false);
  expect(sync).toHaveBeenCalledOnce();
  expect(save.mock.invocationCallOrder[1]).toBeLessThan(sync.mock.invocationCallOrder[0]);
});

test("an in-flight write cannot close the editor or the native window", async () => {
  const quit = vi.spyOn(api, "quit");
  const realSave = api.saveVault;
  let release!: () => void;
  const save = vi.spyOn(api, "saveVault").mockImplementation(async (id, upgrade) => {
    await new Promise<void>((resolve) => {
      release = resolve;
    });
    return realSave(id, upgrade);
  });
  await openMail();
  change("Название", "Сохраняется");
  fireEvent.click(within(dialog()).getByRole("button", { name: "Сохранить" }));
  await flush();
  expect(save).toHaveBeenCalledOnce();
  escape();
  fireEvent.mouseDown(dialog().parentElement!);
  await act(async () => native.close?.());
  expect(quit).not.toHaveBeenCalled();
  expect(screen.getByRole("dialog", { name: "Изменить запись" })).toBeTruthy();
  expect(screen.queryByRole("dialog", { name: "Закрыть приложение?" })).toBeNull();
  await act(async () => release());
  expect(screen.queryByRole("dialog")).toBeNull();
  expect((await api.listVaults()).find((item) => item.id === "vault-personal")?.dirty).toBe(false);
});

test("entry creation cannot select the recycle bin or a descendant", async () => {
  const snapshot = await api.vaultSnapshot("vault-personal");
  const bin = snapshot.root.children.find((group) => group.isRecycleBin)!;
  bin.children.push({
    id: "bin-descendant",
    name: "Deleted folder",
    notes: null,
    isRecycleBin: false,
    entryCount: 0,
    children: [],
  });
  vi.spyOn(api, "vaultSnapshot").mockResolvedValue(snapshot);
  render(<App />);
  await screen.findByText("Почта");
  click(/^Личное/);
  click("Новая");
  const group = screen.getByLabelText("Группа") as HTMLSelectElement;
  expect([...group.options].map((option) => option.value)).not.toContain("g-bin");
  expect([...group.options].map((option) => option.value)).not.toContain("bin-descendant");
});

test("idle lock hides the form while a pending mutation finishes and preserves a failed draft", async () => {
  vi.useFakeTimers();
  let reject!: (reason: Error) => void;
  vi.spyOn(api, "updateEntry").mockImplementation(
    () =>
      new Promise<EntryDetail>((_, fail) => {
        reject = fail;
      }),
  );
  const lock = vi.spyOn(api, "idleLock");
  render(<App />);
  await flush();
  click(/Почта/);
  await flush();
  click("Изменить");
  change("Пароль", "still-needed");
  fireEvent.click(within(dialog()).getByRole("button", { name: "Сохранить" }));
  await flush();
  await act(async () => vi.advanceTimersByTimeAsync(600001));
  expect(screen.queryByDisplayValue("still-needed")).toBeNull();
  expect(lock).not.toHaveBeenCalled();
  await act(async () => reject(new Error("Не удалось применить")));
  await flush();
  expect(lock).toHaveBeenCalledOnce();
  expect(JSON.parse(lock.mock.calls[0][1]!).password).toBe("still-needed");
});

test("manual mode applies changes in memory without writing the file", async () => {
  localStorage.setItem("passmanager.preferences.v1", JSON.stringify({ autoSave: false }));
  const save = vi.spyOn(api, "saveVault");
  await openMail();
  change("Название", "Ручной режим");
  click("Применить");
  await flush();
  expect(save).not.toHaveBeenCalled();
  expect(screen.getByText("Изменения в зашифрованном черновике. Сохраните базу на диск.")).toBeTruthy();
  expect((await api.listVaults()).find((item) => item.id === "vault-personal")?.dirty).toBe(true);
});

test("saving a legacy format requires consent before upgrading", async () => {
  const realSave = api.saveVault;
  const save = vi.spyOn(api, "saveVault").mockImplementation(async (id, upgrade) => {
    if (!upgrade) throw { code: "upgrade_required", message: "Требуется KDBX 4.1" };
    return realSave(id, upgrade);
  });
  await openMail();
  change("Название", "Старый формат");
  fireEvent.click(within(dialog()).getByRole("button", { name: "Сохранить" }));
  await flush();
  expect(screen.getByRole("dialog", { name: "Обновить формат базы?" })).toBeTruthy();
  expect(save).toHaveBeenCalledExactlyOnceWith("vault-personal", false);
  expect((await api.listVaults()).find((item) => item.id === "vault-personal")?.dirty).toBe(true);
  click("Обновить и сохранить");
  await flush();
  expect(save).toHaveBeenLastCalledWith("vault-personal", true);
  expect((await api.listVaults()).find((item) => item.id === "vault-personal")?.dirty).toBe(false);
});

test("an old read-only database preserves edits for an explicit saved copy", async () => {
  const realList = api.listVaults;
  const realSnapshot = api.vaultSnapshot;
  const legacy = (vault: VaultInfo) =>
    vault.id === "vault-personal" ? { ...vault, canSave: false, format: "KDBX3.1" } : vault;
  vi.spyOn(api, "listVaults").mockImplementation(async () => (await realList()).map(legacy));
  vi.spyOn(api, "vaultSnapshot").mockImplementation(async (id) => {
    const snapshot = await realSnapshot(id);
    return { ...snapshot, vault: legacy(snapshot.vault) };
  });
  const save = vi.spyOn(api, "saveVault");
  await openMail();
  change("Название", "Копия старой базы");
  click("Применить");
  await flush();
  expect(save).not.toHaveBeenCalled();
  expect(screen.getByText("Изменения в зашифрованном черновике. Сохраните копию в формате KDBX 4.1.")).toBeTruthy();
  expect(screen.getByRole("button", { name: "Сохранить как KDBX 4.1…" })).toBeTruthy();
});

test("new server credentials trigger the unsaved-form protection", async () => {
  render(<App />);
  await screen.findByText("Почта");
  click(/^Личное/);
  click("Новая");
  fireEvent.click(screen.getByRole("radio", { name: /Сервер/ }));
  change("Название", "Router");
  change("IP-адрес или имя хоста", "192.0.2.1");
  change("Логин", "root");
  change("Пароль", "first-test-password");
  click("Добавить пользователя");
  change("Логин", "deploy");
  change("Пароль", "second-test-password");
  escape();
  click("Продолжить редактирование");
  expect(screen.getByDisplayValue("second-test-password")).toBeTruthy();
  escape();
  click("Отбросить");
  expect(screen.queryByRole("dialog")).toBeNull();
});

test("late native close cannot quit a new session after idle-lock seals the editor", async () => {
  const quit = vi.spyOn(api, "quit");
  await openMail();
  change("Название", "Черновик перед блокировкой");
  vi.useFakeTimers();
  fireEvent.mouseMove(window);
  const oldList = await api.listVaults();
  let complete!: () => void;
  vi.spyOn(api, "listVaults").mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        complete = () => resolve(oldList);
      }),
  );
  await act(async () => native.close?.());
  await act(async () => {
    await vi.advanceTimersByTimeAsync(600001);
  });
  expect(screen.queryByRole("dialog")).toBeNull();
  await act(async () => complete());
  expect(quit).not.toHaveBeenCalled();
  expect(screen.getByLabelText("Мастер-пароль")).toBeTruthy();
});

test("late password generation keeps the new value masked in an unfocused window", async () => {
  await openMail();
  let deliver!: () => void;
  vi.spyOn(api, "generatePassword").mockImplementation(
    () =>
      new Promise((resolve) => {
        deliver = () => resolve("test-generated-123");
      }),
  );
  click("Сгенерировать пароль");
  click("Сгенерировать");
  vi.spyOn(document, "hasFocus").mockReturnValue(false);
  fireEvent.blur(window);
  await act(async () => deliver());
  expect(screen.getByDisplayValue("test-generated-123").getAttribute("type")).toBe("password");
});


test("editor checkpoints resume after restart and explicit discard clears the recovered form", async () => {
  const id = "vault-personal";
  const snapshot = api.vaultSnapshot;
  vi.spyOn(api, "vaultSnapshot").mockImplementation(async (id) => ({
    ...(await snapshot(id)), editorSession: "session-before-restart",
  }));
  const checkpoint = vi.spyOn(api, "checkpointEditor");
  await openMail();
  change("Пароль", "unsent-after-crash");
  await waitFor(() => expect(checkpoint).toHaveBeenCalledOnce());
  const [vaultId, session, sequence, serialized] = checkpoint.mock.calls[0]!;
  expect([vaultId, session, sequence]).toEqual([id, "session-before-restart", 1]);
  expect(JSON.parse(serialized!).password).toBe("unsent-after-crash");
  cleanup();

  await api.lockVault(id, true);
  const unlock = api.unlockVault;
  vi.spyOn(api, "unlockVault").mockImplementation(async (id, password) => ({
    ...(await unlock(id, password)), editorSession: "session-after-restart", editorDraft: serialized,
  }));
  render(<App />);
  fireEvent.click(await screen.findByRole("button", { name: "Личное" }));
  fireEvent.change(screen.getByLabelText("Мастер-пароль"), { target: { value: "demo" } });
  click("Разблокировать");
  await screen.findByDisplayValue("unsent-after-crash");
  click("Отмена");
  click("Отбросить");
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(checkpoint).toHaveBeenLastCalledWith(id, "session-after-restart", expect.any(Number));
  expect((await api.entryDetail(id, "e-mail")).password).not.toBe("unsent-after-crash");
});

test("submitting the editor supersedes an in-flight recovery checkpoint", async () => {
  const id = "vault-personal";
  const snapshot = api.vaultSnapshot;
  vi.spyOn(api, "vaultSnapshot").mockImplementation(async (id) => ({
    ...(await snapshot(id)), editorSession: "submission-session",
  }));
  let finishCheckpoint!: () => void;
  const checkpoint = vi.spyOn(api, "checkpointEditor").mockImplementationOnce(() =>
    new Promise((resolve) => { finishCheckpoint = resolve; }),
  );
  const update = vi.spyOn(api, "updateEntry");
  await openMail();
  change("Название", "Восстановленная почта");
  await waitFor(() => expect(checkpoint).toHaveBeenCalledOnce());
  fireEvent.click(within(dialog()).getByRole("button", { name: "Сохранить" }));
  await waitFor(() => expect(update).toHaveBeenCalledOnce());
  expect(update.mock.calls[0]?.[0]).toBe(id);
  expect(update.mock.calls[0]?.[4]).toEqual({ session: "submission-session", sequence: 2 });
  await act(async () => finishCheckpoint());
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect((await api.entryDetail(id, "e-mail")).title).toBe("Восстановленная почта");
});
