// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import App from "./App";
import { api, dialogs } from "./lib/api";
import { createMockApi } from "./lib/mock";
import { loadSettings, PreferencesDialog } from "./components/Preferences";

beforeEach(() => {
  vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));
  Object.assign(api, createMockApi());
});
afterEach(() => {
  cleanup();
  localStorage.clear();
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
async function personal() {
  render(<App />);
  await screen.findByText("Почта");
  click(/^Личное/);
}
test("первый выбор базы доступен после загрузки снимков и не сбрасывается", async () => {
  const snapshot = await api.vaultSnapshot("vault-personal");
  let finish!: () => void;
  const pending = new Promise<void>((resolve) => { finish = resolve; });
  const load = vi.spyOn(api, "vaultSnapshot").mockImplementationOnce(async () => {
    await pending;
    return snapshot;
  });
  render(<App />);
  await flush();
  expect(load).toHaveBeenCalledWith("vault-personal");
  expect(screen.getByText("Загружаем базы…")).toBeTruthy();
  expect(screen.queryByRole("button", { name: /^Работа$/ })).toBeNull();
  await act(async () => { finish(); });
  fireEvent.click(await screen.findByRole("button", { name: /^Работа$/ }));
  await flush();
  expect(screen.getByRole("heading", { name: "Работа" })).toBeTruthy();
  expect(screen.getByLabelText("Мастер-пароль")).toBeTruthy();
});
test("из корзины можно вернуть запись в выбранную группу", async () => {
  await personal();
  click(/^Корзина/);
  expect(screen.queryByRole("button", { name: "Новая" })).toBeNull();
  click(/Черновик/);
  await screen.findByRole("article");
  click("Восстановить в…");
  expect(screen.queryByRole("option", { name: /Recycle Bin|Корзина/ })).toBeNull();
  change("Куда восстановить", "g-social");
  click("Восстановить");
  await flush();
  const entry = await api.entryDetail("vault-personal", "e-draft");
  expect(entry.groupId).toBe("g-social");
  expect(entry.inRecycleBin).toBe(false);
  expect(await api.searchEntries("Черновик")).toHaveLength(1);
  expect((await api.vaultSnapshot("vault-personal")).vault.dirty).toBe(false);
});
test("удалённую ветку можно восстановить с записями, подгруппа корзины не предлагается для создания", async () => {
  await personal();
  click("Удалить «Соцсети»");
  click("В корзину");
  await flush();
  expect(await api.searchEntries("GitHub")).toHaveLength(0);
  click("Новая");
  expect(screen.queryByRole("option", { name: /Соцсети|Recycle Bin|Корзина/ })).toBeNull();
  click("Отмена");
  click("Восстановить группу «Соцсети»");
  click("Восстановить");
  await flush();
  expect(await api.searchEntries("GitHub")).toHaveLength(1);
});
test("быстрая отмена удаления возвращает запись в прежнюю группу", async () => {
  await personal();
  click(/GitHub/);
  await screen.findByRole("article");
  click("Удалить запись");
  click("В корзину");
  await flush();
  click("Отменить удаление");
  await flush();
  const entry = await api.entryDetail("vault-personal", "e-github");
  expect(entry.inRecycleBin).toBe(false);
  expect(entry.groupId).toBe("g-social");
});
test("настройки переживают перезапуск, ручной режим не пишет KDBX, буфер и блокировка используют выбранные интервалы", async () => {
  const copied = vi.spyOn(api, "copySecret");
  const save = vi.spyOn(api, "saveVault");
  await personal();
  click("Настройки");
  fireEvent.click(screen.getByRole("checkbox", { name: /Автосохранение/ }));
  fireEvent.click(screen.getByRole("checkbox", { name: /обновления из облака/ }));
  change("Блокировать при бездействии", "1");
  change("Очищать скопированный секрет", "5");
  click("Применить");
  expect(loadSettings()).toEqual({ idleMinutes: 1, clipboardSeconds: 5, autoSave: false, backgroundSync: false });
  cleanup();
  await personal();
  click(/Почта/);
  await screen.findByRole("article");
  click("Скопировать: Пароль");
  expect(copied).toHaveBeenCalledWith(expect.any(String), 5);
  click("Изменить");
  change("Название", "Правка");
  const apply = within(screen.getByRole("dialog")).getByRole("button", { name: /Применить|Сохранить/ });
  fireEvent.click(apply);
  await flush();
  expect(save).not.toHaveBeenCalled();
  expect((await api.vaultSnapshot("vault-personal")).vault.dirty).toBe(true);
  vi.useFakeTimers();
  fireEvent.mouseMove(window);
  await act(async () => {
    await vi.advanceTimersByTimeAsync(60_001);
  });
  expect(screen.getByLabelText("Мастер-пароль")).toBeTruthy();
});
test("глубина локальных резервных копий меняется только после применения настроек", async () => {
  const setRetention = vi.spyOn(api, "setBackupRetention");
  function openSettings() {
    const dialog = render(
      <PreferencesDialog
        open
        settings={loadSettings()}
        onSave={vi.fn()}
        onClose={() => dialog.unmount()}
        onCreateVault={vi.fn()}
        vaults={[]}
        touchIdStatuses={{}}
        touchIdBusy={false}
        onChangeTouchId={async () => null}
      />,
    );
  }
  openSettings();
  await flush();
  const retention = () => screen.getByLabelText<HTMLSelectElement>("Копий на каждую базу");
  expect(retention().value).toBe("10");
  fireEvent.change(retention(), { target: { value: "3" } });
  click("Отмена");
  expect(setRetention).not.toHaveBeenCalled();

  openSettings();
  await flush();
  fireEvent.change(retention(), { target: { value: "5" } });
  click("Применить");
  await flush();
  expect(setRetention).toHaveBeenCalledWith(5);
  expect(screen.queryByRole("dialog")).toBeNull();
  openSettings();
  await flush();
  expect(retention().value).toBe("5");
});
test("секрет снова скрыт при уходе из окна", async () => {
  await personal();
  click(/Почта/);
  await screen.findByRole("article");
  click("Показать значение");
  expect(screen.getByRole("button", { name: "Скрыть значение" })).toBeTruthy();
  fireEvent.blur(window);
  expect(screen.queryByRole("button", { name: "Скрыть значение" })).toBeNull();
});

test("при восстановлении в корень остальные удалённые записи остаются скрыты", async () => {
  await api.deleteEntry("vault-personal", "e-mail");
  render(<App />);
  await screen.findByText("GitHub");
  click(/^Личное/);
  click(/^Корзина/);
  click(/Черновик/);
  await screen.findByRole("article");
  click("Восстановить в…");
  click("Восстановить");
  await flush();
  expect(screen.queryByRole("button", { name: /Почта/ })).toBeNull();
  expect(screen.getByRole("button", { name: /Черновик/ })).toBeTruthy();
});

test("ошибка перечитывания снимка не повторяет удаление и не отменяет запись на диск", async () => {
  await personal();
  click(/GitHub/);
  await screen.findByRole("article");
  vi.spyOn(api, "vaultSnapshot").mockRejectedValueOnce(new Error("IPC"));
  const deleted = vi.spyOn(api, "deleteEntry");
  const save = vi.spyOn(api, "saveVault");
  click("Удалить запись");
  click("В корзину");
  await flush();
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(deleted).toHaveBeenCalledOnce();
  expect(save).toHaveBeenCalledOnce();
  expect((await api.entryDetail("vault-personal", "e-github")).inRecycleBin).toBe(true);
});

test("при смене записи поздний ответ добавления вложения не подменяет карточку", async () => {
  await personal();
  click(/Почта/);
  await screen.findByRole("article");
  vi.spyOn(dialogs, "pickFile").mockResolvedValue("/demo.txt");
  const add = api.addAttachment;
  let finish!: () => void;
  vi.spyOn(api, "addAttachment").mockImplementation(async (...args) => {
    const updated = await add(...args);
    await new Promise<void>((resolve) => {
      finish = resolve;
    });
    return updated;
  });
  click("Добавить файл");
  await flush();
  click(/GitHub/);
  await flush();
  await act(async () => finish());
  expect(within(screen.getByRole("article")).getByText("GitHub")).toBeTruthy();
  click("Удалить запись");
  expect(screen.getByRole("dialog").textContent).toContain("GitHub");
});

test("ожидание открытия другой базы не позволяет начать параллельное редактирование", async () => {
  await personal();
  const open = api.unlockVault;
  let finish!: () => void;
  vi.spyOn(api, "unlockVault").mockImplementation(async (...args) => {
    await new Promise<void>((resolve) => {
      finish = resolve;
    });
    return open(...args);
  });
  click(/^Работа$/);
  change("Мастер-пароль", "demo");
  click("Разблокировать");
  expect(document.querySelector("[inert]")).toBeTruthy();
  click(/^Личное/);
  click(/Почта/);
  await flush();
  click("Изменить");
  expect(screen.queryByRole("dialog")).toBeNull();
  await act(async () => finish());
  expect(document.querySelector("[inert]")).toBeNull();
});

test("из настроек можно задать пароль новой базы и вернуться к несохранённым настройкам", async () => {
  await personal();
  const pick = vi.spyOn(dialogs, "pickSavePath").mockResolvedValue("/demo.kdbx");
  const create = vi.spyOn(api, "createVault");
  click("Настройки");
  fireEvent.click(screen.getByRole("checkbox", { name: /Автосохранение на диск/ }));
  click("Создать базу с мастер-паролем");
  const dialog = within(screen.getByRole("dialog", { name: "Новая база" }));
  expect(screen.queryByRole("dialog", { name: "Настройки" })).toBeNull();
  expect((dialog.getByLabelText("Мастер-пароль") as HTMLInputElement).type).toBe("password");
  change("Название базы", "Тестовая");
  change("Мастер-пароль", "test-only-123");
  change("Повторите пароль", "test-only-124");
  click("Выбрать файл и создать");
  expect(dialog.getByRole("alert").textContent).toBe("Пароли не совпадают");
  expect(pick).not.toHaveBeenCalled();
  change("Повторите пароль", "test-only-123");
  click("Выбрать файл и создать");
  await screen.findByRole("dialog", { name: "Настройки" });
  expect(create).toHaveBeenCalledExactlyOnceWith("/demo.kdbx", "test-only-123", "Тестовая");
  expect((screen.getByRole("checkbox", { name: /Автосохранение на диск/ }) as HTMLInputElement).checked).toBe(false);
  expect(loadSettings().autoSave).toBe(true);
  expect(JSON.stringify(localStorage)).not.toContain("test-only-123");
  click("Создать базу с мастер-паролем");
  expect((screen.getByLabelText("Мастер-пароль") as HTMLInputElement).value).toBe("");
  expect((screen.getByLabelText("Повторите пароль") as HTMLInputElement).value).toBe("");
});

test("автоблокировка отменяет создание базы из старого диалога выбора пути", async () => {
  await personal();
  let finish!: () => void;
  vi.spyOn(dialogs, "pickSavePath").mockImplementation(
    () =>
      new Promise((resolve) => {
        finish = () => resolve("/demo.kdbx");
      }),
  );
  const create = vi.spyOn(api, "createVault");
  vi.useFakeTimers();
  click("Создать базу");
  change("Название базы", "Новая база");
  change("Мастер-пароль", "test-only-123");
  change("Повторите пароль", "test-only-123");
  click("Выбрать файл и создать");
  fireEvent.mouseMove(window);
  await act(async () => {
    await vi.advanceTimersByTimeAsync(600001);
  });
  await act(async () => finish());
  expect(create).not.toHaveBeenCalled();
  expect(screen.queryByRole("dialog")).toBeNull();
});

test("ручная блокировка ждёт сохранения после удаления", async () => {
  await personal();
  click(/GitHub/);
  await screen.findByRole("article");
  const lock = vi.spyOn(api, "lockAllVaults");
  const snapshot = api.vaultSnapshot;
  let finish!: () => void;
  vi.spyOn(api, "vaultSnapshot").mockImplementationOnce(async (id) => {
    await new Promise<void>((resolve) => {
      finish = resolve;
    });
    return snapshot(id);
  });
  click("Удалить запись");
  click("В корзину");
  await flush();
  click("Заблокировать все базы");
  expect(lock).not.toHaveBeenCalled();
  await act(async () => finish());
  click("Заблокировать все базы");
  await flush();
  expect(lock).toHaveBeenCalledOnce();
});

test("смена окна скрывает пароли в формах разблокировки и редактирования", async () => {
  await personal();
  click(/^Работа$/);
  change("Мастер-пароль", "master-demo");
  click("Показать пароль");
  fireEvent.blur(window);
  expect(screen.getByDisplayValue("master-demo").getAttribute("type")).toBe("password");
  click(/^Личное/);
  click(/Почта/);
  await screen.findByRole("article");
  click("Изменить");
  click("Показать пароль");
  expect(screen.getByLabelText("Пароль").getAttribute("type")).toBe("text");
  fireEvent(document, new Event("visibilitychange"));
  expect(screen.getByLabelText("Пароль").getAttribute("type")).toBe("password");
});
