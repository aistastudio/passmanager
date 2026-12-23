// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { App } from "../../admin/src/App";
import { setLanguage } from "../../i18n/language";
import { accountMessage } from "../account/message";

afterEach(() => {
  cleanup();
  setLanguage("ru");
  vi.unstubAllGlobals();
});

test("вход администратора использует язык сайта и сохраняет почту при смене языка", async () => {
  vi.stubGlobal("fetch", vi.fn(async () => new Response(null, { status: 401 })));
  setLanguage("en");
  render(<App />);
  const email = await screen.findByPlaceholderText("Admin email");
  fireEvent.change(email, { target: { value: "demo@example.com" } });
  fireEvent.change(screen.getByLabelText("Language"), { target: { value: "ru" } });
  expect(screen.getByPlaceholderText("Почта администратора")).toBe(email);
  expect(screen.getByDisplayValue("demo@example.com")).toBeTruthy();
  expect(screen.getByRole("button", { name: "Войти по passkey" })).toBeTruthy();
});

test("ошибки из worker и сервера показываются на языке формы", () => {
  const value = "Аккаунт создан. Войдите с новым паролем. Неверная почта или пароль";
  expect(accountMessage(value)).toBe(value);
  setLanguage("en");
  expect(accountMessage(value)).toBe("Account created. Sign in with your new password. Incorrect email or password");
  expect(accountMessage("Проверьте пароль аккаунта.")).toBe("Check your account password.");
});
