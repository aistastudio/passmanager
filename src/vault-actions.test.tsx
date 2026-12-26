// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import App from "./App";
import { api, dialogs } from "./lib/api";
import { createMockApi } from "./lib/mock";
import { setLanguage } from "../i18n/language";
import { biometricLabel } from "./lib/biometrics";

beforeEach(() => {
  vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));
  Object.assign(api, createMockApi());
});
afterEach(() => {
  cleanup(); vi.restoreAllMocks(); vi.unstubAllGlobals(); vi.useRealTimers(); setLanguage("ru"); localStorage.clear();
});
const click = (name: string | RegExp) => fireEvent.click(screen.getByRole("button", { name }));
const change = (name: string, value: string) => fireEvent.change(screen.getByLabelText(name), { target: { value } });
async function openActions() {
  render(<App />);
  await screen.findByText("Почта");
  click("Действия с базой «Личное»");
  return within(screen.getByRole("dialog"));
}

test("контекстное меню заблокированной базы оставляет доступ к копиям и не позволяет сменить ключи", async () => {
  render(<App />);
  const button = await screen.findByRole("button", { name: /^Работа$/ });
  fireEvent.contextMenu(button);
  const dialog = within(screen.getByRole("dialog"));
  expect(dialog.getByRole("button", { name: /Изменить мастер/ }).hasAttribute("disabled")).toBe(true);
  expect(dialog.getByRole("button", { name: /Переименовать/ }).hasAttribute("disabled")).toBe(true);
  click("Локальные резервные копии");
  expect(await screen.findByRole("dialog", { name: /резервные копии/i })).toBeTruthy();
});

test("переименование меняет только выбранную базу и запускает штатную запись", async () => {
  const save = vi.spyOn(api, "saveVault");
  const rename = vi.spyOn(api, "renameVault");
  const actions = await openActions();
  expect(actions.getByText("Формат")).toBeTruthy();
  click("Переименовать базу");
  change("Название базы", "  Дом  ");
  click("Сохранить");
  await waitFor(() => expect(save).toHaveBeenCalledWith("vault-personal", false));
  expect(rename).toHaveBeenCalledWith("vault-personal", "Дом");
  expect(await screen.findByRole("button", { name: /^Дом/ })).toBeTruthy();
  const pick = vi.spyOn(dialogs, "pickSavePath").mockResolvedValue(null);
  click(/^Дом/);
  click("Сохранить как…");
  expect(pick).toHaveBeenCalledWith("/Users/demo/Documents/Личное-copy.kdbx", true);
});

test("изменение ключей проверяет подтверждение, показывает отказ и не записывает секреты в настройки", async () => {
  const rotate = vi.spyOn(api, "changeVaultCredentials").mockRejectedValueOnce({ code: "wrong_password", message: "Неверный пароль" });
  await openActions();
  click(/Изменить мастер/);
  change("Текущий мастер-пароль", "old-only-test");
  change("Новый мастер-пароль", "new-only-test");
  change("Повторите пароль", "incorrect");
  click("Сохранить изменения");
  expect(rotate).not.toHaveBeenCalled();
  expect(screen.getByRole("alert").textContent).toBe("Пароли не совпадают");
  change("Повторите пароль", "new-only-test");
  click("Сохранить изменения");
  await screen.findByText("Неверный пароль");
  rotate.mockRejectedValueOnce({ code: "io", message: "Ошибка записи" });
  click("Сохранить изменения");
  await screen.findByText(/Проверьте быструю разблокировку/);
  click("Сохранить изменения");
  await screen.findByText("Ключи базы изменены");
  expect(rotate).toHaveBeenCalledTimes(3);
  expect(JSON.stringify(localStorage)).not.toContain("only-test");
});

test("при создании только с ключ-файлом не передаётся ранее введённый пароль", async () => {
  const create = vi.spyOn(api, "createVault");
  vi.spyOn(dialogs, "pickSavePath").mockResolvedValueOnce("/tmp/key.keyx").mockResolvedValueOnce("/tmp/demo.kdbx");
  const key = vi.spyOn(api, "createKeyFile");
  render(<App />);
  await screen.findByText("Почта");
  click("Создать базу");
  change("Название базы", "Ключ");
  change("Мастер-пароль", "unwanted-password");
  click("Создать ключ-файл");
  const only = await screen.findByRole("checkbox", { name: /Только ключ-файл/ });
  fireEvent.click(only);
  expect(screen.queryByLabelText("Мастер-пароль")).toBeNull();
  click("Выбрать файл и создать");
  await waitFor(() => expect(create).toHaveBeenCalledWith("/tmp/demo.kdbx", "", "Ключ", "/tmp/key.keyx"));
  expect(key).toHaveBeenCalledExactlyOnceWith("/tmp/key.keyx");
  expect(JSON.stringify(localStorage)).not.toContain("key.keyx");
});

test("для разблокировки ключ-файлом пустой пароль не вызывает биометрию", async () => {
  const unlock = vi.spyOn(api, "unlockVault");
  const bio = vi.spyOn(api, "unlockVaultTouchId");
  vi.spyOn(dialogs, "pickFile").mockResolvedValueOnce("/tmp/key.keyx");
  render(<App />);
  fireEvent.click(await screen.findByRole("button", { name: /^Работа$/ }));
  click("Выбрать ключ-файл");
  await screen.findByText("key.keyx");
  click("Разблокировать");
  await screen.findByText("Прод-сервер");
  expect(unlock).toHaveBeenCalledExactlyOnceWith("vault-work", "", "/tmp/key.keyx");
  expect(bio).not.toHaveBeenCalled();
});

test("поздний ответ выбора пути после закрытия не создаёт ключ", async () => {
  let finish!: (value: string) => void;
  vi.spyOn(dialogs, "pickSavePath").mockReturnValueOnce(new Promise((resolve) => { finish = resolve; }));
  const key = vi.spyOn(api, "createKeyFile");
  const ui = render(<App />);
  await screen.findByText("Почта");
  click("Создать базу");
  click("Создать ключ-файл");
  ui.unmount();
  await act(async () => finish("/tmp/after.keyx"));
  expect(key).not.toHaveBeenCalled();
});

test("убрать ключ-файл можно только после явного подтверждения", async () => {
  const rotate = vi.spyOn(api, "changeVaultCredentials");
  vi.spyOn(dialogs, "pickFile").mockResolvedValue("/tmp/current.keyx");
  await openActions();
  click(/Изменить мастер/);
  fireEvent.click(within(screen.getByRole("group", { name: "Текущий ключ-файл" })).getByText("Выбрать ключ-файл"));
  await screen.findByText("current.keyx");
  change("Новый мастер-пароль", "replacement");
  change("Повторите пароль", "replacement");
  click("Сохранить изменения");
  expect(rotate).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("checkbox", { name: /Убрать ключ-файл и оставить/ }));
  click("Сохранить изменения");
  await waitFor(() => expect(rotate).toHaveBeenCalledWith("vault-personal",
    expect.objectContaining({ currentKeyFile: "/tmp/current.keyx", newKeyFile: undefined, newPassword: "replacement" })));
});

test("массовая операция из списка базы запускает автосохранение один раз", async () => {
  const save = vi.spyOn(api, "saveVault");
  const apply = vi.spyOn(api, "applyBulk");
  render(<App />);
  await screen.findByText("Почта");
  click(/^Личное/);
  click("Выбрать несколько");
  const rows = screen.getAllByRole("checkbox", { name: /^Выбрать запись/ });
  fireEvent.click(rows[0]);
  fireEvent.click(rows[1]);
  click("Действия…");
  change("Действие", "tags");
  change("Теги через запятую", "demo");
  click("Применить");
  await waitFor(() => expect(save).toHaveBeenCalledExactlyOnceWith("vault-personal", false));
  expect(apply.mock.calls[0][0].entryIds).toHaveLength(2);
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
});

test("в Windows название биометрии меняется в обеих локалях без искажения имени базы", () => {
  vi.spyOn(navigator, "platform", "get").mockReturnValue("Win32");
  expect(biometricLabel("Включить Touch ID для {0}", "Touch ID")).toBe("Включить Windows Hello для Touch ID");
  setLanguage("en");
  expect(biometricLabel("Разблокировать с Touch ID")).toBe("Unlock with Windows Hello");
});
