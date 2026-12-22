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
const change = (name: string, value: string) =>
  fireEvent.change(screen.getByLabelText(name, { selector: "input,textarea,select" }), { target: { value } });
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

const sampleKey = "-----BEGIN OPENSSH PRIVATE KEY-----\nZHVtbXk=\n-----END OPENSSH PRIVATE KEY-----\n";
function newServer() {
  click(/^Личное/);
  click("Новая");
  fireEvent.click(screen.getByRole("radio", { name: /Сервер/ }));
  change("Название", "Edge router");
  change("Устройство", "Маршрутизатор");
  change("IP-адрес или имя хоста", "192.0.2.7");
  change("Логин", "netadmin");
  change("Пароль", "secret-one");
}

test("a router supports password, key-only and combined access without mixing credentials", async () => {
  const copied = vi.spyOn(api, "copySecret").mockResolvedValue(undefined);
  const create = vi.spyOn(api, "createEntry");
  render(<App />);
  await screen.findByText("Почта");
  newServer();
  change("Протокол", "HTTPS");
  expect(screen.getByDisplayValue("443")).toBeTruthy();
  click("Добавить пользователя");
  change("Логин", "deploy");
  change("Протокол", "SSH");
  change("Порт", "2222");
  fireEvent.paste(screen.getByLabelText("Приватный SSH-ключ"), { clipboardData: { getData: () => sampleKey } });
  change("Парольная фраза", "secret-key-phrase");
  click("Создать");
  const article = await screen.findByRole("article");
  expect(article.textContent).not.toContain("secret-one");
  click("Скопировать: Пароль");
  expect(copied).toHaveBeenLastCalledWith("secret-one", 20);
  click(/deploy.*SSH/);
  expect(screen.queryByRole("button", { name: "Скопировать: Пароль" })).toBeNull();
  expect(article.textContent).not.toContain("ZHVtbXk");
  click("Скопировать: SSH-ключ");
  expect(copied).toHaveBeenLastCalledWith(sampleKey, 20);
  click("Скопировать: Парольная фраза");
  expect(copied).toHaveBeenLastCalledWith("secret-key-phrase", 20);
  expect(create.mock.calls[0][2].customFields).toContainEqual({
    key: "Passmanager.Access.2.PrivateKey",
    value: sampleKey,
    protected: true,
  });
  expect(await api.searchEntries("deploy")).toHaveLength(1);
  expect(await api.searchEntries("ZHVtbXk")).toHaveLength(0);
  click("Изменить");
  fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: /deploy/ }));
  change("Пароль", "secret-two");
  fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Сохранить" }));
  await flush();
  expect(screen.getByText("Пароль и ключ")).toBeTruthy();
  click("Изменить");
  // Редактор открывает тот же доступ, который выбран в карточке.
  expect(screen.getByDisplayValue("deploy")).toBeTruthy();
  fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: /netadmin/ }));
  click("Удалить пользователя");
  click("Удалить доступ");
  expect(screen.getByDisplayValue("deploy")).toBeTruthy();
  fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Сохранить" }));
  await flush();
  expect(await api.searchEntries("netadmin")).toHaveLength(0);
  click("Скопировать: Пароль");
  expect(copied).toHaveBeenLastCalledWith("secret-two", 20);
  click("Скопировать: SSH-ключ");
  expect(copied).toHaveBeenLastCalledWith(sampleKey, 20);
});

test("incomplete accounts are not saved and idle lock restores the active account and its file", async () => {
  vi.useFakeTimers();
  const create = vi.spyOn(api, "createEntry");
  render(<App />);
  await flush();
  newServer();
  click("Добавить пользователя");
  change("Логин", "ops");
  change("Порт", "65536");
  click("Создать");
  expect(screen.getByText(/от 1 до 65535/)).toBeTruthy();
  change("Порт", "22");
  fireEvent.paste(screen.getByLabelText("Приватный SSH-ключ"), {
    clipboardData: { getData: () => "ssh-ed25519 not-private" },
  });
  expect(screen.getByText(/Публичный/)).toBeTruthy();
  click("Создать");
  expect(create).not.toHaveBeenCalled();
  fireEvent.change(screen.getByLabelText("Файл приватного ключа"), {
    target: { files: [{ size: sampleKey.length, text: async () => sampleKey }] },
  });
  await flush();
  expect(screen.getByText("Приватный SSH-ключ добавлен")).toBeTruthy();
  await act(async () => {
    await vi.advanceTimersByTimeAsync(600001);
  });
  expect(screen.queryByRole("dialog")).toBeNull();
  change("Мастер-пароль", "demo");
  click("Разблокировать");
  await flush();
  expect(screen.getByDisplayValue("ops")).toBeTruthy();
  expect(screen.getByText("Приватный SSH-ключ добавлен")).toBeTruthy();
  click("Создать");
  await flush();
  expect(create.mock.calls[0][2].customFields).toContainEqual({
    key: "Passmanager.Access.2.PrivateKey",
    value: sampleKey,
    protected: true,
  });
});

test("failed key import blocks password-only save until dismissed, and hosts cannot contain credentials", async () => {
  const create = vi.spyOn(api, "createEntry");
  render(<App />);
  await screen.findByText("Почта");
  newServer();
  change("IP-адрес или имя хоста", "ssh://admin:test@router");
  click("Создать");
  expect(screen.getByText(/без логина, пароля и пути/)).toBeTruthy();
  change("IP-адрес или имя хоста", "2001:db8::1");
  fireEvent.change(screen.getByLabelText("Файл приватного ключа"), { target: { files: [{ size: 131073 }] } });
  click("Создать");
  expect(screen.getByText(/превышает 128/)).toBeTruthy();
  expect(create).not.toHaveBeenCalled();
  click("Отменить импорт");
  click("Создать");
  await screen.findByRole("article");
  expect(create.mock.calls[0][2].url).toBe("2001:db8::1");
  expect(create.mock.calls[0][2].password).toBe("secret-one");
});

test("switching types requires confirmation and removing a key also clears its passphrase", async () => {
  const create = vi.spyOn(api, "createEntry");
  render(<App />);
  await screen.findByText("Почта");
  newServer();
  fireEvent.paste(screen.getByLabelText("Приватный SSH-ключ"), { clipboardData: { getData: () => sampleKey } });
  change("Парольная фраза", "phrase-to-remove");
  fireEvent.click(screen.getByRole("radio", { name: /^Логин/ }));
  expect(screen.getByText(/Остальные доступы/)).toBeTruthy();
  click("Отмена смены типа");
  expect(screen.getByDisplayValue("phrase-to-remove")).toBeTruthy();
  click("Убрать ключ");
  click("Удалить ключ и фразу");
  expect(screen.queryByLabelText("Парольная фраза")).toBeNull();
  click("Создать");
  await screen.findByRole("article");
  const input = create.mock.calls[0][2];
  expect(input.password).toBe("secret-one");
  expect(input.customFields.some((field) => /PrivateKey|Passphrase/.test(field.key))).toBe(false);
});
