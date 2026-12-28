// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import App from "./App";
import { api, type OsSessionStatus } from "./lib/api";
import { createMockApi } from "./lib/mock";

const native = vi.hoisted(() => ({ notify: undefined as ((event: { payload: OsSessionStatus }) => void) | undefined }));
vi.mock("@tauri-apps/api/event", () => ({
  listen: async (name: string, handler: typeof native.notify) => {
    if (name === "os-session-changed") native.notify = handler;
    return () => {};
  },
}));
vi.mock("@tauri-apps/api/webview", () => ({ getCurrentWebview: () => ({ onDragDropEvent: async () => () => {} }) }));
vi.mock("./lib/api", async (original) => ({ ...(await original<typeof import("./lib/api")>()), isMock: false }));

const inactive: OsSessionStatus = { epoch: 1, revision: 1, blocked: true, sealed: false, failed: false, needsAck: false };
const resumed: OsSessionStatus = { epoch: 1, revision: 4, blocked: false, sealed: true, failed: false, needsAck: false };

beforeEach(() => {
  vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));
  localStorage.clear();
  const mock = createMockApi();
  Object.assign(api, mock, {
    vaultSnapshot: async (id: string) => ({ ...(await mock.vaultSnapshot(id)), editorSession: "editor-session" }),
  });
});
afterEach(() => {
  cleanup();
  native.notify = undefined;
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

const click = (name: string | RegExp) => fireEvent.click(screen.getByRole("button", { name }));

async function showMail() {
  render(<App />);
  await screen.findByText("Почта");
  click(/Почта/);
  await screen.findByRole("article");
}

test("системная блокировка сразу скрывает форму и передаёт не отправленный черновик", async () => {
  const seal = vi.spyOn(api, "osSessionSeal").mockImplementation(async (_epoch, editor) => {
    await api.idleLock(editor?.id, editor?.text);
    return { ...inactive, revision: 2, sealed: true };
  });
  await showMail();
  click("Изменить");
  fireEvent.change(screen.getByLabelText("Название"), { target: { value: "Последняя правка" } });
  await act(async () => native.notify!({ payload: inactive }));
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(screen.queryByRole("article")).toBeNull();
  expect(screen.getByRole("status").textContent).toBe("Все базы заблокированы");
  expect(seal).toHaveBeenCalledWith(1, expect.objectContaining({ id: "vault-personal", text: expect.stringContaining("Последняя правка") }));
  const acknowledge = vi.spyOn(api, "osSessionStatus").mockResolvedValue(resumed);
  await act(async () => native.notify!({ payload: { ...resumed, revision: 3, blocked: true, needsAck: true } }));
  expect(acknowledge).toHaveBeenCalledWith(1);
  fireEvent.change(await screen.findByLabelText("Мастер-пароль"), { target: { value: "demo" } });
  click("Разблокировать");
  await waitFor(() => {
    expect((screen.getByLabelText("Название") as HTMLInputElement).value).toBe("Последняя правка");
  });
});

test("при пропущенном уведомлении возврат в окно сбрасывает старую карточку", async () => {
  const seal = vi.spyOn(api, "osSessionSeal");
  const status = vi.spyOn(api, "osSessionStatus");
  await showMail();
  await api.idleLock();
  status.mockResolvedValue(resumed);
  fireEvent.focus(window);
  await waitFor(() => expect(screen.queryByRole("article")).toBeNull());
  expect(await screen.findByLabelText("Мастер-пароль")).toBeTruthy();
  expect(seal).not.toHaveBeenCalled();
});

test("системная блокировка получает черновик после размонтирования обычной автоблокировкой", async () => {
  let rejectIdle!: (cause: unknown) => void;
  const idleResponse = new Promise<Awaited<ReturnType<typeof api.idleLock>>>((_, reject) => {
    rejectIdle = reject;
  });
  const nativeIdle = api.idleLock;
  const idle = vi.spyOn(api, "idleLock").mockReturnValueOnce(idleResponse);
  const seal = vi.spyOn(api, "osSessionSeal").mockImplementation(async (_epoch, editor) => {
    await nativeIdle(editor?.id, editor?.text);
    return { ...inactive, revision: 2, sealed: true };
  });
  const unlock = vi.spyOn(api, "unlockVault");
  await showMail();
  click("Изменить");
  fireEvent.change(screen.getByLabelText("Название"), { target: { value: "Черновик между блокировками" } });

  const clock = vi.spyOn(Date, "now").mockReturnValue(Date.now() + 600_001);
  fireEvent.focus(window);
  clock.mockRestore();
  expect(idle).toHaveBeenCalledTimes(1);
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(screen.getByRole("status").textContent).toBe("Блокировка баз…");

  await act(async () => {
    // Rust rejects the idle request once the native event has closed the IPC gate.
    rejectIdle({ code: "locked", message: "База заблокирована" });
    native.notify!({ payload: inactive });
  });
  expect(seal).toHaveBeenCalledWith(1, expect.objectContaining({
    id: "vault-personal",
    session: "editor-session",
    sequence: expect.any(Number),
    text: expect.stringContaining("Черновик между блокировками"),
  }));
  vi.spyOn(api, "osSessionStatus").mockResolvedValue(resumed);
  await act(async () => native.notify!({ payload: { ...resumed, revision: 3, blocked: true, needsAck: true } }));
  fireEvent.change(await screen.findByLabelText("Мастер-пароль"), { target: { value: "demo" } });
  click("Разблокировать");
  expect(unlock).toHaveBeenCalledWith("vault-personal", "demo", undefined, 1);
  await waitFor(() => {
    expect((screen.getByLabelText("Название") as HTMLInputElement).value).toBe("Черновик между блокировками");
  });
});

test("если Windows не передаёт события сна или блокировки, приложение предупреждает пользователя", async () => {
  vi.spyOn(api, "osSessionStatus").mockResolvedValue({
    ...resumed, epoch: 0, monitoringFailed: true,
  });
  await showMail();
  expect(screen.getByRole("alert").textContent).toContain("Блокируйте базы вручную");
});
