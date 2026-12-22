import { afterEach, expect, test, vi } from "vitest";

const { api, overview, login, init } = vi.hoisted(() => ({
  api: vi.fn(),
  overview: vi.fn(),
  init: vi.fn(),
  login: {
    start: vi.fn(() => "opaque-start"),
    finish: vi.fn(() => "opaque-finish"),
    name: vi.fn(() => "Расшифровано"),
    free: vi.fn(),
  },
}));
vi.mock("../generated/auth", () => ({
  default: init,
  Login: vi.fn(function () {
    return login;
  }),
}));
vi.mock("../account/api", () => ({
  api,
  overview,
  ApiError: class extends Error {
    constructor(
      public status: number,
      message: string,
      public code?: string,
    ) {
      super(message);
    }
  },
}));

afterEach(() => {
  vi.unstubAllGlobals();
  vi.resetModules();
  vi.clearAllMocks();
});

test("повторная аутентификация привязана к вызову операции, токены устройства не запрашиваются", async () => {
  const worker = { postMessage: vi.fn(), onmessage: vi.fn() };
  vi.stubGlobal("self", worker);
  api.mockResolvedValueOnce({ challengeId: "challenge", response: "opaque-response" }).mockResolvedValueOnce(undefined);
  const account = { email: "fixture@example.com", vaults: [], devices: [], logins: [] };
  overview.mockResolvedValue(account);
  await import("../account/login.worker");
  const payload = {
    email: account.email,
    password: "temporary-test-password",
    register: false,
    securityAction: { type: "revokeDevice", id: "local-id" },
  };
  await worker.onmessage({ data: payload });
  expect(api.mock.calls).toEqual([
    ["/account/api/security/start", { request: "opaque-start", action: payload.securityAction }],
    ["/account/api/security/finish", { challengeId: "challenge", finalization: "opaque-finish" }],
  ]);
  expect(login.finish).toHaveBeenCalledWith(account.email, payload.password, "opaque-response");
  expect(worker.postMessage).toHaveBeenCalledWith({ account });
  expect(login.free).toHaveBeenCalledOnce();
});

test("завершение всех сессий не создаёт новую сессию", async () => {
  const worker = { postMessage: vi.fn(), onmessage: vi.fn() };
  vi.stubGlobal("self", worker);
  api.mockResolvedValueOnce({ challengeId: "challenge", response: "opaque-response" }).mockResolvedValueOnce(undefined);
  await import("../account/login.worker");
  await worker.onmessage({
    data: {
      email: "fixture@example.com",
      password: "temporary-test-password",
      register: false,
      securityAction: { type: "logoutAll" },
    },
  });
  expect(api.mock.calls.map(([url]) => url)).toEqual(["/account/api/security/start", "/account/api/security/finish"]);
  expect(overview).not.toHaveBeenCalled();
  expect(worker.postMessage).toHaveBeenCalledWith({ signedOut: true });
});
