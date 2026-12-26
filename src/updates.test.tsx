// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { UpdateSettings } from "./components/UpdateSettings";
import { api } from "./lib/api";
import { setLanguage } from "../i18n/language";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  setLanguage("ru");
});

test("unsigned builds never request updates", async () => {
  const check = vi.spyOn(api, "checkUpdate");
  render(<UpdateSettings />);
  await screen.findByText(/обновления в этой сборке отключены/);
  expect(screen.queryByRole("button")).toBeNull();
  expect(check).not.toHaveBeenCalled();
});

test("checking never installs, and installation uses only the announced version", async () => {
  setLanguage("en");
  vi.spyOn(api, "updateInfo").mockResolvedValue({ current: "0.7.0", enabled: true });
  const check = vi.spyOn(api, "checkUpdate").mockResolvedValue("0.7.1");
  const install = vi.spyOn(api, "installUpdate").mockResolvedValue(undefined);
  render(<UpdateSettings />);
  const button = await screen.findByRole("button", { name: "Check for updates" });
  expect(check).not.toHaveBeenCalled();
  fireEvent.click(button);
  const confirm = await screen.findByRole("button", { name: "Install update" });
  expect(install).not.toHaveBeenCalled();
  expect(screen.getByRole("status").textContent).toContain("0.7.1");
  fireEvent.click(confirm);
  fireEvent.click(confirm);
  await screen.findByText(/Restart Passmanager/);
  expect(install).toHaveBeenCalledExactlyOnceWith("0.7.1");
});

test("on install failure the UI requests a fresh check and never reports success", async () => {
  vi.spyOn(api, "updateInfo").mockResolvedValue({ current: "0.7.0", enabled: true });
  vi.spyOn(api, "checkUpdate").mockResolvedValueOnce("0.7.1").mockResolvedValueOnce(null);
  vi.spyOn(api, "installUpdate").mockRejectedValue({ code: "update_failed", message: "Ошибка проверки" });
  render(<UpdateSettings />);
  fireEvent.click(await screen.findByRole("button", { name: "Проверить обновления" }));
  fireEvent.click(await screen.findByRole("button", { name: "Установить обновление" }));
  expect((await screen.findByRole("alert")).textContent).toBe("Ошибка проверки");
  fireEvent.click(screen.getByRole("button", { name: "Проверить обновления" }));
  await screen.findByText(/Установлена последняя версия/);
  expect(screen.queryByRole("alert")).toBeNull();
});
