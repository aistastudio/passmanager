// @vitest-environment jsdom
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, test } from "vitest";
import { EntrySymbol } from "./components/EntrySymbol";

afterEach(cleanup);

test("инициал логина не заменяет доступное название типа и не загружает изображение", () => {
  const { rerender } = render(<EntrySymbol kind={null} title="Работа" />);
  expect(screen.getByRole("img", { name: "Логин" }).textContent).toBe("Р");
  expect(document.querySelector("img")).toBeNull();
  rerender(<EntrySymbol kind="server" title="Работа" />);
  expect(screen.getByRole("img", { name: /Сервер/ }).querySelector("svg")).toBeTruthy();
  rerender(<EntrySymbol kind="unknown" title="" />);
  expect(screen.getByRole("img", { name: "Логин" }).querySelector("svg")).toBeTruthy();
});
