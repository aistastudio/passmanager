// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { Dashboard } from "../account/Dashboard";
import { accountAvailability, type Overview } from "../account/api";
import { AvailabilityNotice, SignupLink } from "../account/Availability";

const account: Overview = {
  email: "fixture@example.com",
  expiresIn: 100,
  maxDevices: 3,
  maxVaults: 2,
  devices: [{ id: "local-id", name: "Ноутбук", platform: "macOS", seen: "2026-01-02T10:00:00Z" }],
  vaults: [],
  logins: [],
};

const worker = { postMessage: vi.fn(), terminate: vi.fn(), onmessage: vi.fn() };
const reply = (data: object) => act(() => worker.onmessage({ data }));
const click = (name: string) => fireEvent.click(screen.getByRole("button", { name }));
beforeEach(() => {
  vi.stubGlobal(
    "Worker",
    vi.fn(function () {
      return worker;
    }),
  );
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.clearAllMocks();
});

function dashboard(data = account) {
  const handlers = { onUpdated: vi.fn(), onSignedOut: vi.fn(), onRefresh: vi.fn() };
  render(<Dashboard account={data} restored={false} {...handlers} />);
  return handlers;
}

function confirm() {
  const input = screen.getByLabelText<HTMLInputElement>("Подтвердите пароль аккаунта");
  fireEvent.change(input, { target: { value: "temporary-test-password" } });
  click("Подтвердить");
  expect(input.value).toBe("");
  expect(input.disabled).toBe(true);
}

test("отзыв выбранного устройства требует пароль и не запускается при отмене", () => {
  const handlers = dashboard();
  click("Отозвать устройство Ноутбук");
  expect(screen.getByText("Отозвать «Ноутбук»?")).toBeTruthy();
  click("Отмена");
  expect(worker.postMessage).not.toHaveBeenCalled();
  click("Отозвать устройство Ноутбук");
  confirm();
  expect(worker.postMessage).toHaveBeenCalledWith({
    email: account.email,
    password: "temporary-test-password",
    register: false,
    securityAction: { type: "revokeDevice", id: "local-id" },
  });
  const result = { ...account, devices: [] };
  reply({ account: result });
  expect(handlers.onUpdated).toHaveBeenCalledWith(result);
  expect(screen.getByText("Устройство отозвано.")).toBeTruthy();
});

test("при ошибке повторного входа форма остаётся, отзыв всех требует отдельного подтверждения", () => {
  const handlers = dashboard();
  click("Отозвать все устройства");
  confirm();
  expect(worker.postMessage).toHaveBeenCalledWith(
    expect.objectContaining({ securityAction: { type: "revokeDevices" } }),
  );
  reply({ error: "Неверный пароль" });
  expect(screen.getByRole("alert").textContent).toBe("Неверный пароль");
  expect(screen.getByLabelText<HTMLInputElement>("Подтвердите пароль аккаунта").disabled).toBe(false);
  expect(handlers.onUpdated).not.toHaveBeenCalled();
});

test("выход из всех веб-сессий также требует пароль", () => {
  const handlers = dashboard();
  click("Завершить все веб-сессии");
  confirm();
  expect(worker.postMessage).toHaveBeenCalledWith(expect.objectContaining({ securityAction: { type: "logoutAll" } }));
  reply({ signedOut: true });
  expect(handlers.onSignedOut).toHaveBeenCalledOnce();
});

test("адрес первого подключения можно скопировать", async () => {
  const writeText = vi.fn(async () => {});
  vi.stubGlobal("navigator", { clipboard: { writeText } });
  dashboard({ ...account, devices: [] });
  expect(screen.getByLabelText<HTMLInputElement>("Адрес облачного сервера").value).toBe(location.origin);
  click("Скопировать");
  await screen.findByText("Адрес скопирован");
  expect(writeText).toHaveBeenCalledWith(location.origin);
});

test("журнал показывает тип успешного входа и время в порядке, полученном от сервера", () => {
  const recent = [
    { type: "web" as const, date: "2026-01-03T11:00:00Z" },
    { type: "app" as const, date: "2026-01-01T10:00:00Z" },
  ];
  dashboard({ ...account, logins: recent });
  const section = screen.getByRole("heading", { name: "Последние входы" }).closest("section")!;
  const times = Array.from(section.querySelectorAll("time"));
  expect(times.map((time) => time.getAttribute("datetime"))).toEqual(recent.map((login) => login.date));
  expect(times.map((time) => time.textContent)).toEqual(
    recent.map((login) => new Date(login.date).toLocaleString("ru-RU", { dateStyle: "medium", timeStyle: "short" })),
  );
  expect(section.querySelectorAll(".row strong")[0]?.textContent).toBe("Личный кабинет");
  expect(section.querySelectorAll(".row strong")[1]?.textContent).toBe("Приложение");
});

test.each([
  ["open", true, false, "open"],
  ["closed", true, false, "closed"],
  ["open", false, false, "disabled"],
  ["open", true, true, "maintenance"],
] as const)(
  "доступность кабинета учитывает настройки (%s,%s,%s)",
  async (registration, webUi, maintenance, expected) => {
    vi.stubGlobal(
      "fetch",
      vi.fn(
        async () =>
          new Response(
            JSON.stringify({
              registration,
              maintenance,
              features: { webUi },
            }),
          ),
      ),
    );
    expect(await accountAvailability()).toBe(expected);
    render(
      <>
        <SignupLink availability={expected} />
        <AvailabilityNotice availability={expected} />
      </>,
    );
    if (expected === "open")
      expect(screen.getByRole("link", { name: "Создать аккаунт" }).getAttribute("href")).toBe("/account/?register");
    else if (expected === "closed") expect(screen.getByRole("link", { name: "Войти в кабинет" })).toBeTruthy();
    else {
      expect(screen.queryByRole("link")).toBeNull();
      expect(screen.getByRole("status")).toBeTruthy();
    }
  },
);

test("подключение второго компьютера показывает адрес сервера и выбор облака", () => {
  dashboard();
  expect(screen.queryByLabelText("Адрес облачного сервера")).toBeNull();
  click("Подключить ещё один компьютер");
  expect(screen.getByLabelText<HTMLInputElement>("Адрес облачного сервера").value).toBe(location.origin);
  expect(screen.getByText(/Собственный сервер/)).toBeTruthy();
  click("Скрыть инструкцию");
  expect(screen.queryByLabelText("Адрес облачного сервера")).toBeNull();
});
