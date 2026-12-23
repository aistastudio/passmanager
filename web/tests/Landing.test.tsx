// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { Landing } from "../landing";
import { accountAvailability } from "../account/api";

vi.mock("../account/api", () => ({ accountAvailability: vi.fn() }));

afterEach(cleanup);

test("демо скрывает секрет при выборе другой записи и не требует аккаунта", async () => {
  vi.mocked(accountAvailability).mockResolvedValue("open");
  render(<Landing />);
  const links = await screen.findAllByRole("link", { name: "Создать аккаунт" });
  expect(links).toHaveLength(2);
  for (const link of links) expect(link.getAttribute("href")).toBe("/account/?register");
  const demo = within(screen.getByRole("group", { name: /Интерактивный пример/ }));
  fireEvent.click(demo.getByRole("button", { name: "Показать пример секрета" }));
  expect(demo.getByText("demo-password")).toBeTruthy();
  const server = demo.getByRole("button", { name: /Веб-сервер/ });
  fireEvent.click(server);
  expect(server.getAttribute("aria-pressed")).toBe("true");
  expect(demo.queryByText("demo-password")).toBeNull();
  expect(demo.queryByText("demo-ssh-password")).toBeNull();
  expect(demo.getByText("admin · deploy")).toBeTruthy();
  fireEvent.click(demo.getByRole("button", { name: "Показать пример секрета" }));
  expect(demo.getByText("demo-ssh-password")).toBeTruthy();
});

test.each(["closed", "maintenance", "disabled", "unavailable"] as const)(
  "при статусе %s регистрация недоступна на всём лендинге",
  async (state) => {
    vi.mocked(accountAvailability).mockResolvedValue(state);
    render(<Landing />);
    expect(await screen.findAllByRole("status")).toHaveLength(2);
    expect(screen.queryByRole("link", { name: "Создать аккаунт" })).toBeNull();
    expect(screen.queryByRole("link", { name: "Войти" }) !== null).toBe(state === "closed");
  },
);

test("смена языка обновляет описание и FAQ, сохраняя выбор в демо", async () => {
  vi.mocked(accountAvailability).mockResolvedValue("open");
  render(<Landing />);
  await screen.findAllByRole("link", { name: "Создать аккаунт" });
  fireEvent.click(screen.getByRole("button", { name: /Веб-сервер/ }));
  fireEvent.change(screen.getByLabelText("Язык"), { target: { value: "en" } });
  expect(screen.getByRole("button", { name: /Web server/ }).getAttribute("aria-pressed")).toBe("true");
  expect(screen.getAllByRole("link", { name: "Create account" })[0].getAttribute("href")).toBe("/account/?register");
  expect(screen.getByText("Where is my data stored?")).toBeTruthy();
  expect(document.title).toContain("Password manager");
  fireEvent.change(screen.getByLabelText("Language"), { target: { value: "ru" } });
});
