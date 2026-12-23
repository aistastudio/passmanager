// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { languageKey } from "../../i18n/language";
import { AccountPage } from "../account/main";
import type { Overview } from "../account/api";

const account: Overview = {
  email: "fixture@example.com",
  expiresIn: 100,
  maxDevices: 3,
  maxVaults: 2,
  devices: [{ id: "local-id", name: "encrypted-device", platform: "macOS", seen: "2026-01-02T10:00:00Z" }],
  vaults: [{ name: "encrypted-vault", size: 10, updated: "2026-01-02T10:00:00Z", revision: 1 }],
  logins: [],
};

const config = { registration: "open", maintenance: false, features: { webUi: true } };
const channel = {
  close: vi.fn(),
  postMessage: vi.fn(),
  onmessage: vi.fn(),
};
const fetcher = vi.fn();
let revoked = false;
let logoutFails = false;

beforeEach(() => {
  revoked = false;
  logoutFails = false;
  history.replaceState(null, "", "/account/");
  vi.stubGlobal("isSecureContext", true);
  vi.spyOn(document, "visibilityState", "get").mockReturnValue("visible");
  vi.stubGlobal(
    "BroadcastChannel",
    vi.fn(function () {
      return channel;
    }),
  );
  fetcher.mockImplementation(async (url: string) => {
    switch (url) {
      case "/v1/config":
        return new Response(JSON.stringify(config));
      case "/account/api/overview":
        return revoked
          ? new Response(JSON.stringify({ error: { code: "unauthorized", message: "Войдите в личный кабинет" } }), {
              status: 401,
            })
          : new Response(JSON.stringify(account));
      case "/account/api/logout":
        if (logoutFails) throw new TypeError("Network error");
        revoked = true;
        return new Response(null, { status: 204 });
      default:
        throw new Error(`Unexpected request ${url}`);
    }
  });
  vi.stubGlobal("fetch", fetcher);
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  vi.clearAllMocks();
});

async function loggedIn() {
  const view = render(<AccountPage reload={vi.fn()} />);
  await screen.findByRole("heading", { name: account.email });
  expect(screen.getByText("База 1", { exact: true })).toBeTruthy();
  expect(screen.getByText("Устройство 1", { exact: true })).toBeTruthy();
  expect(screen.queryByText("encrypted-vault")).toBeNull();
  expect(screen.queryByText("encrypted-device")).toBeNull();
  return view;
}

test("при возврате в окно аннулированная сервером сессия закрывает кабинет", async () => {
  await loggedIn();
  revoked = true;
  await act(async () => window.dispatchEvent(new Event("focus")));
  await screen.findByText("Сессия завершена. Войдите снова.");
  expect(screen.queryByRole("heading", { name: account.email })).toBeNull();
  expect(screen.queryByText("База 1", { exact: true })).toBeNull();
  expect(screen.queryByText("Устройство 1", { exact: true })).toBeNull();
  expect(screen.getByRole("button", { name: "Войти", exact: true })).toBeTruthy();
  expect(fetcher.mock.calls.filter(([url]) => url === "/account/api/overview")).toHaveLength(2);
});

test("сообщение о выходе в другой вкладке приводит к повторной загрузке страницы", async () => {
  const reload = vi.fn();
  const view = render(<AccountPage reload={reload} />);
  await screen.findByRole("heading", { name: account.email });
  expect(BroadcastChannel).toHaveBeenCalledWith("passmanager-web-session");
  act(() => channel.onmessage(new MessageEvent("message", { data: "logout" })));
  expect(reload).toHaveBeenCalledOnce();
  view.unmount();
  expect(channel.close).toHaveBeenCalledOnce();
});

test("после сетевой ошибки выхода кабинет скрыт и подтверждённый повтор уведомляет другие вкладки", async () => {
  await loggedIn();
  logoutFails = true;
  fireEvent.click(screen.getByRole("button", { name: "Выйти", exact: true }));
  await screen.findByText("Сервер не подтвердил выход. Проверьте соединение и повторите попытку.");
  expect(screen.queryByRole("heading", { name: account.email })).toBeNull();
  expect(screen.queryByRole("button", { name: "Войти", exact: true })).toBeNull();
  expect(channel.postMessage).not.toHaveBeenCalled();

  logoutFails = false;
  fireEvent.click(screen.getByRole("button", { name: "Повторить" }));
  await screen.findByText("Вы вышли из аккаунта.");
  expect(screen.getByRole("button", { name: "Войти", exact: true })).toBeTruthy();
  expect(fetcher.mock.calls.filter(([url]) => url === "/account/api/logout")).toHaveLength(2);
  expect(channel.postMessage).toHaveBeenCalledExactlyOnceWith("logout");
});

test("язык кабинета меняется без повторного входа и повторной загрузки данных", async () => {
  await loggedIn();
  const requests = fetcher.mock.calls.length;
  fireEvent.change(screen.getByLabelText("Язык"), { target: { value: "en" } });
  expect(screen.getByText("Vault 1")).toBeTruthy();
  expect(screen.getByText("Device 1")).toBeTruthy();
  expect(screen.getByRole("heading", { name: account.email })).toBeTruthy();
  expect(fetcher.mock.calls).toHaveLength(requests);
  fireEvent.change(screen.getByLabelText("Language"), { target: { value: "ru" } });
});

test("смена языка в соседней вкладке не очищает форму регистрации", async () => {
  revoked = true;
  history.replaceState(null, "", "/account/?register");
  render(<AccountPage reload={vi.fn()} />);
  const email = await screen.findByLabelText("Электронная почта");
  fireEvent.change(email, { target: { value: "demo@example.com" } });
  localStorage.setItem(languageKey, "en");
  fireEvent(window, new StorageEvent("storage", { key: languageKey, newValue: "en" }));
  expect(screen.getByLabelText("Email address")).toBe(email);
  expect(screen.getByDisplayValue("demo@example.com")).toBeTruthy();
  expect(screen.getByRole("heading", { name: "Create account" })).toBeTruthy();
  fireEvent.change(screen.getByLabelText("Language"), { target: { value: "ru" } });
});
