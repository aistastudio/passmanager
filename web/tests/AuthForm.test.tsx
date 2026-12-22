// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { AuthForm } from "../account/AuthForm";

const email = "test@example.com";
const password = "test-password-only";
const input = (label: string) => screen.getByLabelText<HTMLInputElement>(label);
const fill = (label: string, value: string) => fireEvent.change(input(label), { target: { value } });
const click = (name: string) => fireEvent.click(screen.getByRole("button", { name }));
const worker = { postMessage: vi.fn(), terminate: vi.fn(), onmessage: vi.fn() };
const reply = (data: object) =>
  act(() => {
    worker.onmessage({ data });
  });

beforeEach(() => {
  history.replaceState(null, "", "/account/?register");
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

function submit(confirm = password) {
  fill("Электронная почта", email);
  fill("Пароль аккаунта", password);
  fill("Повторите пароль", confirm);
  click("Создать аккаунт");
}

test("при смене режима сохраняется почта, пароль не переносится", () => {
  render(<AuthForm registrationOpen notice="" onSuccess={vi.fn()} />);
  fill("Электронная почта", email);
  fill("Пароль аккаунта", password);
  click("Войти");
  expect(input("Электронная почта").value).toBe(email);
  expect(input("Пароль аккаунта").value).toBe("");
  expect(location.search).toBe("");
});

test("закрытая регистрация оставляет только вход", () => {
  render(<AuthForm registrationOpen={false} notice="" onSuccess={vi.fn()} />);
  expect(screen.queryByLabelText("Повторите пароль")).toBeNull();
  expect(screen.getByRole("status").textContent).toContain("закрыта");
  expect(screen.getByRole("button", { name: "Войти" })).toBeTruthy();
});

test("несовпадающие пароли не уходят в worker, после отправки оба поля очищаются", () => {
  const success = vi.fn();
  render(<AuthForm registrationOpen notice="" onSuccess={success} />);
  submit("another-password");
  expect(screen.getByRole("alert").textContent).toContain("не совпадают");
  expect(worker.postMessage).not.toHaveBeenCalled();
  fill("Повторите пароль", password);
  click("Создать аккаунт");
  expect(worker.postMessage).toHaveBeenCalledWith({ email, password, register: true });
  expect(input("Пароль аккаунта").value).toBe("");
  expect(input("Повторите пароль").value).toBe("");
  reply({ account: { email } });
  expect(success).toHaveBeenCalledWith({ email });
  expect(location.search).toBe("");
});

test("повторная регистрация предлагает вход и сохраняет только адрес", () => {
  render(<AuthForm registrationOpen notice="" onSuccess={vi.fn()} />);
  submit();
  reply({ login: true, error: "Этот адрес уже зарегистрирован" });
  expect(screen.getByRole("alert").textContent).toContain("зарегистрирован");
  expect(input("Электронная почта").value).toBe(email);
  expect(input("Пароль аккаунта").value).toBe("");
  expect(input("Пароль аккаунта").autocomplete).toBe("current-password");
});

test("код подтверждения можно запросить ещё раз и ввести с начальным нулём", async () => {
  const fetch = vi.fn(async () => new Response("{}"));
  vi.stubGlobal("fetch", fetch);
  render(<AuthForm registrationOpen notice="" onSuccess={vi.fn()} />);
  submit();
  reply({ verify: true });
  expect(screen.queryByLabelText("Пароль аккаунта")).toBeNull();
  fill("Код из письма", "123456");
  click("Отправить код ещё раз");
  await screen.findByText(/Новый код отправлен/);
  expect(input("Код из письма").value).toBe("");
  expect(fetch).toHaveBeenCalledWith(
    "/v1/auth/verify/resend",
    expect.objectContaining({ body: JSON.stringify({ email }) }),
  );
  fill("Код из письма", "012345");
  click("Подтвердить");
  await screen.findByText(/Почта подтверждена/);
  expect(fetch).toHaveBeenCalledWith(
    "/v1/auth/verify",
    expect.objectContaining({ body: JSON.stringify({ email, code: "012345" }) }),
  );
  expect(input("Электронная почта").value).toBe(email);
  expect(input("Пароль аккаунта").value).toBe("");
});
