// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, renderHook, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { CloudDialog } from "./components/CloudDialog";
import { ToastProvider } from "./components/ui/Toast";
import { useBackgroundSync } from "./hooks/useBackgroundSync";
import { api } from "./lib/api";
import { PASSMANAGER_CLOUD_URL, releaseCloudUrl } from "./lib/cloud";
import { createMockApi } from "./lib/mock";
import type { SyncConfigInfo, VaultInfo, VaultSyncStatus } from "./lib/types";

const account = { userId: "test-user", email: "fixture@example.com" };
const serverUrl = "https://example.com";
const connected: SyncConfigInfo = { serverUrl, account, deviceId: "test-device", vaults: [] };
const status: VaultSyncStatus = {
  vaultId: "local",
  remoteId: "remote",
  name: "Test",
  revision: 1,
  localChanged: false,
  lastAction: "upToDate",
  lastError: null,
  lastWarning: null,
  conflictCopy: null,
  merge: null,
  remoteRevision: 2,
  lastCheckedAt: "2026-01-02T03:04:05Z",
};
const vault: VaultInfo = {
  id: "local",
  path: "local.kdbx",
  name: "Test",
  locked: false,
  dirty: false,
  format: "KDBX 4.1",
  canSave: true,
  needsUpgrade: false,
  missing: false,
  entryCount: 0,
  groupCount: 1,
};
const config = { ...connected, vaults: [status] };

function click(name: string) {
  fireEvent.click(screen.getByRole("button", { name }));
}

function fill(label: string, value: string) {
  fireEvent.change(screen.getByLabelText(label, { selector: "input" }), { target: { value } });
}

function dialog(value = connected, onChanged = vi.fn(async () => {})) {
  return render(
    <ToastProvider>
      <CloudDialog open config={value} vaults={[]} onChanged={onChanged} onClose={() => {}} />
    </ToastProvider>,
  );
}

const flush = () =>
  act(async () => {
    await Promise.resolve();
  });

beforeEach(() => {
  Object.assign(api, createMockApi());
  vi.spyOn(document, "hidden", "get").mockReturnValue(false);
  vi.spyOn(navigator, "onLine", "get").mockReturnValue(true);
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

test("список облачных баз отличает ошибку, пустой ответ и найденные базы", async () => {
  const request = vi
    .spyOn(api, "syncRemoteVaults")
    .mockRejectedValueOnce(new Error("network"))
    .mockResolvedValueOnce([])
    .mockResolvedValueOnce([{ id: "abc", name: "Удалённая", revision: 3, size: 12 }]);
  dialog();
  await screen.findByText(/Не удалось загрузить список облачных баз/);
  click("Повторить");
  await screen.findByText("Нет новых баз для подключения.");
  click("Обновить список");
  await screen.findByText("Удалённая");
  expect(screen.getByText("Скачать в новый файл")).toBeTruthy();
  expect(request).toHaveBeenCalledTimes(3);
});

test("встроенное облако доступно в разработке, адрес release задаётся при сборке", async () => {
  expect(PASSMANAGER_CLOUD_URL).toBe("http://localhost:18789");
  expect(releaseCloudUrl()).toBeNull();
  expect(releaseCloudUrl(" https://cloud.example.com/ ")).toBe("https://cloud.example.com");
  expect(releaseCloudUrl("http://cloud.example.com")).toBeNull();
  expect(releaseCloudUrl("https://admin:secret@cloud.example.com")).toBeNull();
  const connect = vi.spyOn(api, "syncSetServer").mockResolvedValue(connected);
  dialog({ ...connected, serverUrl: null, account: null });
  expect(screen.getByRole("radio", { name: "Облако Passmanager" })).toHaveProperty("checked", true);
  expect(screen.queryByLabelText("Адрес сервера")).toBeNull();
  click("Подключиться");
  await flush();
  expect(connect).toHaveBeenCalledWith("http://localhost:18789");
});

test("свой сервер сохраняется при повторном открытии настройки и требует подтверждения смены аккаунта", async () => {
  const connect = vi.spyOn(api, "syncSetServer").mockResolvedValue(connected);
  dialog();
  click("Аккаунт");
  click("Изменить сервер");
  expect(screen.getByRole("radio", { name: "Собственный сервер" })).toHaveProperty("checked", true);
  expect(screen.getByLabelText("Адрес сервера")).toHaveProperty("value", serverUrl);
  fill("Адрес сервера", "https://other.example.com");
  click("Подключиться");
  expect(connect).not.toHaveBeenCalled();
  click("Сменить сервер");
  await flush();
  expect(connect).toHaveBeenCalledWith("https://other.example.com");
});

test("регистрация проверяет длину и подтверждение пароля; вход сохраняет совместимость", async () => {
  const login = vi.spyOn(api, "syncLogin").mockResolvedValue({ status: "verification_required", email: account.email });
  const register = vi
    .spyOn(api, "syncRegister")
    .mockResolvedValue({ status: "verification_required", email: account.email });
  dialog({ ...connected, account: null });
  fireEvent.click(screen.getByRole("tab", { name: "Регистрация" }));
  fill("Почта", account.email);
  fill("Пароль аккаунта", "short");
  click("Создать аккаунт");
  expect(screen.getByRole("alert").textContent).toContain("12 символов");
  fill("Пароль аккаунта", "long-enough-password");
  fill("Повторите пароль", "other-password");
  click("Создать аккаунт");
  expect(screen.getByRole("alert").textContent).toContain("не совпадают");
  expect(register).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("tab", { name: "Вход" }));
  fill("Пароль аккаунта", "legacy");
  click("Войти");
  await flush();
  expect(login).toHaveBeenCalledWith(account.email, "legacy");
});

test("закрытая регистрация не предлагает создание аккаунта", async () => {
  vi.spyOn(api, "syncServerConfig").mockResolvedValue({
    apiVersion: 1,
    registration: "closed",
    emailVerification: false,
    plansEnabled: false,
    maintenance: false,
  });
  dialog({ ...connected, account: null });
  await screen.findByText("Регистрация на сервере закрыта.");
  expect(screen.getByRole("tab", { name: "Регистрация" })).toHaveProperty("disabled", true);
});

test("отзыв устройства требует явного подтверждения и объясняет судьбу локальной копии", async () => {
  vi.spyOn(api, "syncDevices").mockResolvedValue([
    {
      id: "device",
      name: "Ноутбук",
      current: false,
      revoked: false,
      platform: "macOS",
      createdAt: "2026-01-01",
      lastSeenAt: "2026-01-02",
    },
  ]);
  const revoke = vi.spyOn(api, "syncRevokeDevice").mockResolvedValue(undefined);
  dialog();
  expect(screen.queryByText("Ноутбук")).toBeNull();
  click("Устройства");
  await screen.findByText("Ноутбук");
  click("Отозвать");
  expect(revoke).not.toHaveBeenCalled();
  expect(screen.getByRole("alert").textContent).toContain("локальные копии");
  click("Отозвать устройство");
  await flush();
  expect(revoke).toHaveBeenCalledWith("device");
});

test("фоновая проверка не блокирует редактор, скачивание защищает только конкретную базу", async () => {
  let completeCheck!: (statuses: VaultSyncStatus[]) => void;
  let completeDownload!: (value: VaultSyncStatus) => void;
  vi.spyOn(api, "syncCheckUpdates").mockImplementation(
    () =>
      new Promise((resolve) => {
        completeCheck = resolve;
      }),
  );
  const download = vi.spyOn(api, "syncBackground").mockImplementation(
    () =>
      new Promise((resolve) => {
        completeDownload = resolve;
      }),
  );
  const onChanged = vi.fn(async () => {});
  const options = { enabled: true, config, vaults: [vault], paused: false, onChanged };
  const hook = renderHook((props) => useBackgroundSync(props), { initialProps: options });
  expect(hook.result.current.runningRef.current).toBeNull();
  expect(hook.result.current.checking).toBe(true);
  hook.rerender({ ...options, paused: true });
  await act(async () => completeCheck([status]));
  expect(download).not.toHaveBeenCalled();
  hook.rerender(options);
  await act(async () => completeCheck([status]));
  expect(download).toHaveBeenCalledWith(vault.id, serverUrl, account.userId, status.remoteId, status.revision);
  expect(hook.result.current.runningRef.current).toBe(vault.id);
  fireEvent(window, new Event("focus"));
  fireEvent(window, new Event("online"));
  expect(download).toHaveBeenCalledTimes(1);
  await act(async () => completeDownload({ ...status, lastAction: "pulled" }));
  expect(onChanged).toHaveBeenCalledWith([vault.id]);
  expect(hook.result.current.runningRef.current).toBeNull();
});

test.each(["dirty", "conflict", "localChanged"] as const)("фон не скачивает базу с состоянием %s", async (problem) => {
  const affected =
    problem === "conflict"
      ? { ...status, conflictCopy: "copy.kdbx" }
      : problem === "localChanged"
        ? { ...status, localChanged: true }
        : status;
  vi.spyOn(api, "syncCheckUpdates").mockResolvedValue([affected]);
  const download = vi.spyOn(api, "syncBackground");
  renderHook(() =>
    useBackgroundSync({
      enabled: true,
      config: { ...config, vaults: [affected] },
      paused: false,
      vaults: [{ ...vault, dirty: problem === "dirty" }],
      onChanged: async () => {},
    }),
  );
  await flush();
  expect(download).not.toHaveBeenCalled();
});

test.each(["pulled", "unknown"] as const)(
  "при отключении фона начатая загрузка (%s) обновляет снимок до снятия блокировки",
  async (outcome) => {
    let finish!: () => void;
    let refresh!: () => void;
    vi.spyOn(api, "syncCheckUpdates").mockResolvedValue([status]);
    vi.spyOn(api, "syncBackground").mockImplementation(
      () =>
        new Promise((resolve, reject) => {
          finish = () =>
            outcome === "pulled" ? resolve({ ...status, lastAction: "pulled" }) : reject(new Error("persist failed"));
        }),
    );
    const changed = vi.fn(
      () =>
        new Promise<void>((resolve) => {
          refresh = resolve;
        }),
    );
    const options = { enabled: true, config, vaults: [vault], paused: false, onChanged: changed };
    const hook = renderHook((props) => useBackgroundSync(props), { initialProps: options });
    await flush();
    expect(hook.result.current.runningRef.current).toBe(vault.id);
    hook.rerender({ ...options, enabled: false });
    await act(async () => finish());
    expect(changed).toHaveBeenCalledWith([vault.id]);
    expect(hook.result.current.runningRef.current).toBe(vault.id);
    await act(async () => refresh());
    expect(hook.result.current.runningRef.current).toBeNull();
  },
);

test("фоновая проверка игнорирует запоздавший ответ после смены аккаунта", async () => {
  let complete!: (statuses: VaultSyncStatus[]) => void;
  vi.spyOn(api, "syncCheckUpdates").mockImplementation(
    () =>
      new Promise((resolve) => {
        complete = resolve;
      }),
  );
  const download = vi.spyOn(api, "syncBackground");
  const props = { enabled: true, config, vaults: [vault], paused: false, onChanged: async () => {} };
  const hook = renderHook((value) => useBackgroundSync(value), { initialProps: props });
  hook.rerender({ ...props, config: { ...config, account: { ...account, userId: "other-account" } } });
  await act(async () => complete([status]));
  expect(download).not.toHaveBeenCalled();
});

test("проверяет изменения при фокусе, восстановлении сети и каждую минуту", async () => {
  vi.useFakeTimers();
  const check = vi.spyOn(api, "syncCheckUpdates").mockResolvedValue([]);
  renderHook(() =>
    useBackgroundSync({
      enabled: true,
      config,
      vaults: [vault],
      paused: false,
      onChanged: async () => {},
    }),
  );
  await flush();
  expect(check).toHaveBeenCalledTimes(1);
  await act(async () => {
    window.dispatchEvent(new Event("focus"));
  });
  await act(async () => {
    window.dispatchEvent(new Event("online"));
  });
  await act(async () => {
    await vi.advanceTimersByTimeAsync(60_000);
  });
  expect(check).toHaveBeenCalledTimes(4);
});

const conflicted = { ...connected, vaults: [{ ...status, revision: 2, conflictCopy: "cloud-copy.kdbx" }] };
const preview = {
  localValid: true,
  remoteValid: true,
  token: "preview-id",
  copyPath: "cloud-copy.kdbx",
  localModified: "2026-03-01T00:00:00Z",
  localSize: 123,
  remoteSize: 567,
  changes: [{ kind: "modified" as const, title: "Gateway", remoteTitle: "Edge" }],
  total: 1,
  reason: null,
};

test.each([true, false])(
  "замена при конфликте требует подтверждения и проверенной версии (облако %s)",
  async (useRemote) => {
    const compare = vi.spyOn(api, "syncConflictPreview").mockResolvedValue(preview);
    const resolve = vi.spyOn(api, "syncResolve").mockResolvedValue(status);
    vi.spyOn(api, "syncRevisions").mockResolvedValue([
      {
        revision: 2,
        deviceId: "phone",
        size: 567,
        sha256: "hash",
        restoredFrom: null,
        createdAt: "2026-03-02T00:00:00Z",
      },
    ]);
    vi.spyOn(api, "syncDevices").mockResolvedValue([
      { id: "phone", name: "Телефон", platform: "ios", lastSeenAt: "", createdAt: "", current: false, revoked: false },
    ]);
    const changed = vi.fn(async () => {});
    dialog(conflicted, changed);
    click("Сравнить версии");
    await flush();
    expect(compare).toHaveBeenCalledWith("local", "remote", 2);
    expect(screen.getByText("Gateway → Edge")).toBeTruthy();
    expect(screen.getByText("Телефон")).toBeTruthy();
    const action = useRemote ? "Выбрать облачную" : "Выбрать локальную";
    click(action);
    expect(document.activeElement?.textContent).toBe("Отмена");
    click("Отмена");
    click(action);
    expect(resolve).not.toHaveBeenCalled();
    click("Подтвердить замену");
    await flush();
    expect(resolve).toHaveBeenCalledWith("local", useRemote, "preview-id");
    expect(changed).toHaveBeenCalledWith(["local"]);
  },
);

test("конфликт без сети и без ключа можно сохранить в виде двух независимых файлов", async () => {
  vi.spyOn(api, "syncConflictPreview").mockResolvedValue({
    ...preview,
    reason: "База заблокирована",
    changes: [],
    total: 0,
  });
  vi.spyOn(api, "syncRevisions").mockRejectedValue(new Error("offline"));
  const keep = vi.spyOn(api, "syncKeepBoth").mockResolvedValue({ ...status, vaultId: preview.copyPath });
  const resolve = vi.spyOn(api, "syncResolve");
  const changed = vi.fn(async () => {});
  dialog(conflicted, changed);
  click("Сравнить версии");
  await flush();
  expect(screen.getByText("База заблокирована")).toBeTruthy();
  expect(screen.queryByText("Различий в записях не найдено")).toBeNull();
  click("Оставить обе");
  expect(keep).not.toHaveBeenCalled();
  click("Сохранить обе базы");
  await flush();
  expect(keep).toHaveBeenCalledWith("local", "preview-id");
  expect(resolve).not.toHaveBeenCalled();
  expect(changed).toHaveBeenCalledWith(["local", preview.copyPath]);
});

test("ошибка сравнения блокирует выбор, а устаревший результат требует нового сравнения", async () => {
  const compare = vi
    .spyOn(api, "syncConflictPreview")
    .mockRejectedValueOnce(new Error("Ошибка чтения"))
    .mockResolvedValueOnce(preview)
    .mockResolvedValue({ ...preview, token: "fresh" });
  const resolve = vi
    .spyOn(api, "syncResolve")
    .mockRejectedValueOnce(new Error("Файл изменился"))
    .mockResolvedValue(status);
  const changed = vi.fn(async () => {});
  dialog(conflicted, changed);
  click("Сравнить версии");
  await flush();
  expect(screen.queryByText("Выбрать облачную")).toBeNull();
  click("Повторить сравнение");
  await flush();
  click("Выбрать локальную");
  click("Подтвердить замену");
  await flush();
  expect(changed).toHaveBeenCalledWith(["*"]);
  expect(screen.queryByText("Подтвердить замену")).toBeNull();
  click("Сравнить версии");
  await flush();
  click("Выбрать локальную");
  click("Подтвердить замену");
  await flush();
  expect(compare).toHaveBeenCalledTimes(3);
  expect(resolve).toHaveBeenLastCalledWith("local", false, "fresh");
});

test.each([true, false])("повреждённую версию нельзя выбрать основной (локальная исправна %s)", async (localValid) => {
  vi.spyOn(api, "syncConflictPreview").mockResolvedValue({
    ...preview,
    reason: "Ошибка формата KDBX",
    localValid,
    remoteValid: !localValid,
  });
  dialog(conflicted);
  click("Сравнить версии");
  await flush();
  expect(screen.getByText("Ошибка формата KDBX")).toBeTruthy();
  expect(Boolean(screen.queryByText("Выбрать локальную"))).toBe(localValid);
  expect(Boolean(screen.queryByText("Выбрать облачную"))).toBe(!localValid);
  expect(Boolean(screen.queryByText("Оставить обе"))).toBe(!localValid);
});

test("доступ к Keychain запрашивается только по кнопке, после отмены и focus нет повтора", async () => {
  const locked = { code: "keyring_locked", message: "Связка ключей закрыта" };
  const remote = vi.spyOn(api, "syncRemoteVaults").mockRejectedValueOnce(locked).mockResolvedValue([]);
  const devices = vi.spyOn(api, "syncDevices").mockRejectedValueOnce(locked).mockResolvedValue([]);
  const unlock = vi.spyOn(api, "syncUnlock").mockRejectedValueOnce(new Error("Отменено")).mockResolvedValue(undefined);
  const allow = "Разрешить доступ к связке ключей";
  dialog(config);
  await screen.findByRole("button", { name: allow });
  expect(unlock).not.toHaveBeenCalled();
  click(allow);
  await screen.findByText("Отменено");
  fireEvent.focus(window);
  fireEvent(window, new Event("online"));
  await flush();
  expect(unlock).toHaveBeenCalledTimes(1);
  expect(unlock).toHaveBeenCalledWith(serverUrl, account.userId);
  expect(remote).toHaveBeenCalledTimes(1);
  click(allow);
  await screen.findByText("Нет новых баз для подключения.");
  expect(screen.queryByRole("button", { name: allow })).toBeNull();
  expect(unlock).toHaveBeenCalledTimes(2);
  expect(remote).toHaveBeenCalledTimes(2);
  expect(devices).toHaveBeenCalledTimes(2);
});
