// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import App from "./App";
import { api } from "./lib/api";
import { createMockApi } from "./lib/mock";
import { deviceTypeLabel, protocolLabel } from "./lib/device";
import { ENTRY_KINDS, KIND_FIELDS } from "./lib/entryTypes";
import { formatBytes, formatDate, pluralize } from "./lib/format";
import { errorMessage } from "./lib/errors";
import { en, t } from "./i18n";
import { en as web } from "../web/i18n";
import { en as admin } from "../admin/src/i18n";
import { languageKey, setLanguage } from "../i18n/language";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  setLanguage("ru");
  localStorage.clear();
});

test("переключение языка сохраняет выбранную базу, введённый пароль и названия записей", async () => {
  vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));
  Object.assign(api, createMockApi());
  render(<App />);
  fireEvent.click(await screen.findByRole("button", { name: /^Работа$/ }));
  const password = screen.getByLabelText("Мастер-пароль") as HTMLInputElement;
  fireEvent.change(password, { target: { value: "demo" } });
  fireEvent.change(screen.getByLabelText("Язык"), { target: { value: "en" } });
  expect(document.documentElement.lang).toBe("en");
  expect(screen.getByLabelText("Master password")).toBe(password);
  expect(password.value).toBe("demo");
  expect(localStorage.getItem(languageKey)).toBe("en");
  expect(screen.getByRole("searchbox", { name: "Search all unlocked vaults" })).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "Unlock" }));
  await screen.findByText("Прод-сервер");
  fireEvent.change(screen.getByLabelText("Language"), { target: { value: "ru" } });
  expect(screen.getByText("Прод-сервер")).toBeTruthy();
  expect(screen.getByRole("button", { name: "Настройки" })).toBeTruthy();
});

test("настройка читается после перезапуска, неверный язык и недоступное хранилище безопасны", async () => {
  localStorage.setItem(languageKey, "en");
  vi.resetModules();
  expect((await import("../i18n/language")).getLanguage()).toBe("en");
  localStorage.setItem(languageKey, "invalid");
  vi.resetModules();
  expect((await import("../i18n/language")).getLanguage()).toBe("ru");
  vi.stubGlobal("localStorage", { getItem() { throw new Error(); }, setItem() { throw new Error(); } });
  vi.resetModules();
  const store = await import("../i18n/language");
  expect(store.getLanguage()).toBe("ru");
  store.setLanguage("en");
  expect(store.getLanguage()).toBe("en");
});

test("меняются только подписи, формат даты и множественное число, ключи KDBX стабильны", () => {
  const keys = KIND_FIELDS.card.map((field) => field.key);
  const ru = formatDate(1700000000);
  setLanguage("en");
  expect(formatDate(1700000000)).not.toBe(ru);
  expect(formatBytes(1024)).toBe("1.0 KB");
  expect(pluralize(21, [t("запись"), t("записи"), t("записей")])).toBe("entries");
  expect(ENTRY_KINDS.find((kind) => kind.id === "server")?.label).toBe("Server / network");
  expect(KIND_FIELDS.card[0].label).toBe("Card number");
  expect(KIND_FIELDS.card.map((field) => field.key)).toEqual(keys);
  expect(deviceTypeLabel("Маршрутизатор")).toBe("Router");
  expect(deviceTypeLabel("Сервер №4")).toBe("Сервер №4");
  expect(protocolLabel("Другой")).toBe("Other");
  expect(t("Удалить «{0}»", "Тест $& {0}")).toBe("Delete “Тест $& {0}”");
});

test("известные ошибки сервера и KDBX переводятся, незнакомые сообщения и пути сохраняются", () => {
  setLanguage("en");
  expect(errorMessage({ code: "wrong_password", message: "Неверный пароль" })).toBe("Incorrect password");
  expect(errorMessage("Сервер: Достигнут лимит устройств (5)")).toBe("Server: Device limit reached (5)");
  expect(errorMessage("Файл недоступен: /Личное/База")).toBe("File unavailable: /Личное/База");
  expect(errorMessage("Новая ошибка")).toBe("Новая ошибка");
});

test("все английские переводы заполнены, плейсхолдеры и пробелы по краям сохранены", () => {
  for (const catalog of [en, web, admin]) {
    for (const [source, translated] of Object.entries(catalog)) {
      expect(translated.trim(), source).not.toBe("");
      expect(translated, source).not.toMatch(/[а-яё]/i);
      expect(translated.match(/\{\d+\}/g)?.sort(), source).toEqual(source.match(/\{\d+\}/g)?.sort());
      expect(translated.trimStart() === translated, source).toBe(source.trimStart() === source);
      expect(translated.trimEnd() === translated, source).toBe(source.trimEnd() === source);
    }
  }
});
