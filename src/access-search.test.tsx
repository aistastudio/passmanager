// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import App from "./App";
import { api } from "./lib/api";
import { createMockApi } from "./lib/mock";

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
const change = (label: string, value: string) => fireEvent.change(screen.getByLabelText(label), { target: { value } });
const search = (value: string) => change("Поиск по всем открытым базам", value);
const vault = "vault-personal";
async function prepare() {
  const accountFields = Array.from({ length: 19 }, (_, i) => {
    const n = i + 2;
    const field = (key: string, value: string, secure = false) => ({
      key: `Passmanager.Access.${n}.${key}`,
      value,
      protected: secure,
    });
    return [
      field("Username", n === 20 ? "deploy" : "ops" + n),
      field("Password", "demo-only-" + n, true),
      field("Protocol", n === 20 ? "RDP" : "SSH"),
      field("Port", n === 20 ? "3389" : "22"),
      ...(n === 20
        ? [
            field("Role", "Администратор"),
            field("Environment", "Тестовый стенд"),
            field("Address", "mgmt.example.com"),
            field("RotateAt", "2020-04-04"),
            field("Totp", "GEZDGNBVGY3TQOJQ", true),
          ]
        : []),
    ];
  }).flat();
  return api.createEntry(vault, "g-root", {
    title: "Gateway",
    username: "root",
    password: "demo-root",
    url: "gw.example.com",
    notes: "",
    totp: null,
    kind: "server",
    tags: ["rack-42"],
    customFields: [{ key: "Passmanager.Address.1", value: "mgmt.example.com", protected: false }, ...accountFields],
  });
}

test("поиск открывает двадцатый доступ, его TOTP, адрес и редактор вместо первого пользователя", async () => {
  const entry = await prepare();
  const copy = vi.spyOn(api, "copySecret").mockResolvedValue(undefined);
  const totp = vi.spyOn(api, "totpCode").mockResolvedValue({ code: "273401", period: 30, remaining: 21 });
  render(<App />);
  await screen.findByText("Почта");
  search("DEPLOY");
  const hit = await screen.findByRole("button", { name: /Gateway.*deploy.*RDP.*3389.*mgmt.example.com/ });
  expect(hit.textContent).not.toContain("root");
  expect(JSON.stringify(await api.searchEntries("deploy"))).not.toMatch(/GEZDGNBVGY3TQOJQ|demo-only|demo-root/);
  fireEvent.click(hit);
  const detail = await screen.findByRole("article");
  expect(
    within(detail)
      .getByRole("button", { name: /deploy.*RDP/ })
      .getAttribute("aria-expanded"),
  ).toBe("true");
  expect(detail.textContent).not.toMatch(/GEZDGNBVGY3TQOJQ|demo-only|demo-root/);
  expect(within(detail).getByText("Пора обновить доступ")).toBeTruthy();
  await within(detail).findByText("273 401");
  expect(totp).toHaveBeenCalledWith(vault, entry.id, "20");
  click("Скопировать код TOTP доступа");
  expect(copy).toHaveBeenLastCalledWith("273401", 20);
  click("Скопировать: Пароль");
  expect(copy).toHaveBeenLastCalledWith("demo-only-20", 20);
  click("Скопировать: Адрес доступа");
  expect(copy).toHaveBeenLastCalledWith("mgmt.example.com", 0);
  fireEvent.click(within(detail).getByRole("button", { name: /root.*SSH/ }));
  expect(
    within(detail)
      .getByRole("button", { name: /root.*SSH/ })
      .getAttribute("aria-expanded"),
  ).toBe("true");
  fireEvent.click(hit);
  const reopened = await screen.findByRole("article");
  expect(
    within(reopened)
      .getByRole("button", { name: /deploy.*RDP/ })
      .getAttribute("aria-expanded"),
  ).toBe("true");
  click("Изменить");
  expect(within(screen.getByRole("dialog")).getByDisplayValue("deploy")).toBeTruthy();
});

test("разные доступы одного хоста не смешиваются при навигации с клавиатуры", async () => {
  await prepare();
  const copy = vi.spyOn(api, "copySecret").mockResolvedValue(undefined);
  render(<App />);
  await screen.findByText("Почта");
  search("ops");
  const list = within(await screen.findByRole("region", { name: "Результаты поиска" }));
  const result = await list.findByRole("button", { name: /Gateway.*ops2.*SSH/ });
  fireEvent.click(result);
  await screen.findByRole("article");
  fireEvent.keyDown(result, { key: "ArrowDown" });
  await act(async () => {
    await Promise.resolve();
  });
  expect(list.getByRole("button", { name: /Gateway.*ops3.*SSH/ }).getAttribute("aria-current")).toBe("true");
  click("Скопировать: Пароль");
  expect(copy).toHaveBeenLastCalledWith("demo-only-3", 20);
});

test("фильтры работают без текста, с учётом протокола пользователя и сбрасываются при блокировке", async () => {
  await prepare();
  expect(await api.searchEntries("deploy", { protocol: "SSH" })).toEqual([]);
  expect(await api.searchEntries("mgmt.example.com", { protocol: "RDP" })).toHaveLength(1);
  expect(await api.searchEntries("администратор")).toHaveLength(1);
  expect(await api.searchEntries("стенд")).toHaveLength(1);
  expect(await api.searchEntries("demo-only")).toHaveLength(0);
  expect(await api.searchEntries("GEZDGNBVGY3TQOJQ")).toHaveLength(0);
  render(<App />);
  await screen.findByText("Почта");
  click("Фильтры");
  change("Протокол", "RDP");
  change("Тег", "rack-42");
  click("Применить");
  await screen.findByRole("button", { name: /Gateway.*deploy.*RDP/ });
  expect(screen.queryByText("Почта")).toBeNull();
  click("Заблокировать все базы");
  click("Заблокировать все");
  await screen.findByText("Все базы заблокированы");
  expect(document.body.textContent).not.toMatch(/rack-42|deploy|mgmt.example.com/);
  expect(screen.queryByText("Сбросить фильтры")).toBeNull();
});

test("после восстановления истории прежний номер доступа не открывает чужие реквизиты", async () => {
  // Отделяем штатный опрос TOTP раз в секунду от запроса после восстановления.
  vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
  const entry = await prepare();
  await api.updateEntry(vault, entry.id, entry);
  vi.spyOn(api, "restoreEntry").mockImplementation(async () =>
    api.updateEntry(vault, entry.id, {
      ...entry,
      customFields: entry.customFields.map((f) => (f.value === "deploy" ? { ...f, value: "another-user" } : f)),
    }),
  );
  const totp = vi.spyOn(api, "totpCode").mockResolvedValue({ code: "273401", period: 30, remaining: 21 });
  render(<App />);
  await screen.findByText("Почта");
  search("DEPLOY");
  fireEvent.click(await screen.findByRole("button", { name: /Gateway.*deploy.*RDP/ }));
  await screen.findByText("273 401");
  totp.mockClear();
  fireEvent.click(screen.getByText("История изменений (1)"));
  click("Восстановить");
  const other = await screen.findByRole("button", { name: /another-user.*RDP/ });
  expect(other.getAttribute("aria-expanded")).toBe("false");
  await act(async () => vi.advanceTimersByTimeAsync(1000));
  expect(screen.queryByText("273 401")).toBeNull();
  expect(totp).not.toHaveBeenCalled();
});
