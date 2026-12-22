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
    features: { mobileSync: false, passkeyLogin: false, twoFactor: false, webUi: true },
    plansEnabled: false,
    maintenance: false,
    emailVerification: false,
  };
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(Response.json(settings)));
  render(<ConfigTab me={{ id: "admin", email: "test@example.com", role: "admin" }} plans={[]} />);
  const invite = await screen.findByRole("option", { name: /По приглашениям/ });
  expect((invite as HTMLOptionElement).disabled).toBe(true);
  for (const name of ["Вход по passkey", "Второй фактор", "Мобильная синхронизация"]) {
    const field = screen.getByRole("checkbox", { name }) as HTMLInputElement;
    expect(field.disabled).toBe(true);
    expect(field.checked).toBe(false);
  }
});

test.each(["admin", "operator", "viewer"] as const)("web cabinet permissions for %s", async (role) => {
  const settings = {
    registration: "open",
    defaultPlan: "free",
    rateLimits: { authPerMinute: 20, uploadPerMinute: 10 },
    features: { mobileSync: false, passkeyLogin: false, twoFactor: false, webUi: true },
    plansEnabled: false,
    maintenance: false,
    emailVerification: false,
  };
  const fetchMock = vi
    .fn()
    .mockResolvedValueOnce(Response.json(settings))
    .mockResolvedValueOnce(Response.json({ ...settings, features: { ...settings.features, webUi: false } }));
  vi.stubGlobal("fetch", fetchMock);
  render(<ConfigTab me={{ id: role, email: "test@example.com", role }} plans={[]} />);
  const web = (await screen.findByRole("checkbox", { name: /Веб-кабинет/ })) as HTMLInputElement;
  expect(web.checked).toBe(true);
  expect(web.disabled).toBe(role === "viewer");
  if (role === "viewer") {
    expect(screen.queryByRole("button", { name: "Сохранить" })).toBeNull();
    return;
  }
  fireEvent.click(web);
  fireEvent.click(screen.getByRole("button", { name: "Сохранить" }));
  await screen.findByText("Сохранено");
  expect(fetchMock.mock.calls[1][1].method).toBe("PUT");
  expect(JSON.parse(fetchMock.mock.calls[1][1].body).features).toEqual({ ...settings.features, webUi: false });
});
