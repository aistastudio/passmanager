// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { ConfigTab, UsersTab } from "./src/App";

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

test("account deletion confirms id and vault count and blocks duplicate requests", async () => {
  const confirm = vi.spyOn(window, "confirm").mockReturnValueOnce(false).mockReturnValue(true);
  const fetchMock = vi
    .fn()
    .mockResolvedValueOnce(
      Response.json([{ id: "account-123", vaults: 3, devices: 1, bytes: 40, createdAt: "2026-01-01" }]),
    )
    .mockImplementation(() => new Promise(() => {}));
  vi.stubGlobal("fetch", fetchMock);
  render(<UsersTab me={{ id: "admin", email: "test@example.com", role: "admin" }} plans={[]} />);
  const button = await screen.findByRole("button", { name: "Удалить" });
  fireEvent.click(button);
  expect(confirm).toHaveBeenCalledWith(expect.stringMatching(/account-123.*Баз — 3/));
  expect(fetchMock).toHaveBeenCalledTimes(1);
  fireEvent.click(button);
  fireEvent.click(button);
  expect(fetchMock).toHaveBeenCalledTimes(2);
  expect(fetchMock).toHaveBeenLastCalledWith(
    "/admin/api/users/account-123",
    expect.objectContaining({ method: "DELETE" }),
  );
});

test("planned features and invite registration are unavailable even for an administrator", async () => {
  const settings = {
    registration: "open",
    defaultPlan: "free",
    rateLimits: { authPerMinute: 20, uploadPerMinute: 10 },
    features: { mobileSync: true },
    plansEnabled: false,
    maintenance: false,
    emailVerification: false,
  };
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(Response.json(settings)));
  render(<ConfigTab me={{ id: "admin", email: "test@example.com", role: "admin" }} plans={[]} />);
  const invite = await screen.findByRole("option", { name: /По приглашениям/ });
  expect((invite as HTMLOptionElement).disabled).toBe(true);
  for (const name of ["Вход по passkey", "Второй фактор", "Мобильная синхронизация", "Веб-интерфейс"]) {
    const field = screen.getByRole("checkbox", { name }) as HTMLInputElement;
    expect(field.disabled).toBe(true);
    expect(field.checked).toBe(false);
  }
});
