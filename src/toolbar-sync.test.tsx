// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { createRef, type ComponentProps } from "react";
import { afterEach, expect, test, vi } from "vitest";

import { Toolbar } from "./components/Toolbar";

afterEach(cleanup);

const noop = () => {};

function toolbarProps(): ComponentProps<typeof Toolbar> {
  return {
    query: "",
    onQueryChange: noop,
    searchRef: createRef<HTMLInputElement>(),
    searching: false,
    filters: {},
    onFiltersChange: noop,
    vaults: [],
    tags: [],
    onAddVaults: noop,
    onCreateVault: noop,
    onOpenTotp: noop,
    onOpenCloud: vi.fn(),
    onOpenSettings: noop,
    onLockAll: noop,
    canLockAll: true,
    theme: "light",
    onCycleTheme: noop,
  };
}

const statuses = [
  { kind: "checking", message: "Проверяем облачные версии…", label: "Проверяем…", icon: "lucide-cloud-sync" },
  { kind: "receiving", message: "Получаем обновление базы…", label: "Получаем…", icon: "lucide-cloud-download" },
  {
    kind: "error",
    message: "Не удалось проверить облако. Нет соединения",
    label: "Ошибка",
    icon: "lucide-cloud-exclamation-point",
  },
] as const;

test("cloud button displays each sync status without changing its responsive width or focus", () => {
  const props = toolbarProps();
  const { rerender } = render(<Toolbar {...props} />);

  const cloud = screen.getByRole("button", { name: "Облако" });
  const status = screen.getByRole("status");
  const search = screen.getByRole("searchbox");
  const layout = cloud.className;
  expect(cloud.getAttribute("title")).toBe("Облачная синхронизация");
  expect(layout.split(" ")).toEqual(expect.arrayContaining(["w-9", "xl:w-32"]));
  expect(status.getAttribute("aria-live")).toBe("polite");
  expect(status.textContent).toBe("");
  search.focus();

  for (const { kind, message, label, icon } of statuses) {
    rerender(<Toolbar {...props} syncStatus={{ kind, message }} />);

    expect(screen.getByRole("button", { name: `${label} · Облачная синхронизация. ${message}` })).toBe(cloud);
    expect(cloud.getAttribute("title")).toBe(`Облачная синхронизация. ${message}`);
    expect(cloud.className).toBe(layout);
    expect(within(cloud).getByText(label).className.split(" ")).toEqual(
      expect.arrayContaining(["hidden", "xl:inline"]),
    );
    expect(cloud.querySelector(`svg.${icon}[aria-hidden="true"]`)).toBeTruthy();
    expect(screen.getByRole("status")).toBe(status);
    expect(status.textContent).toBe(message);
    expect(document.activeElement).toBe(search);
  }

  rerender(<Toolbar {...props} syncStatus={null} />);
  expect(screen.getByRole("button", { name: "Облако" })).toBe(cloud);
  expect(cloud.getAttribute("title")).toBe("Облачная синхронизация");
  expect(cloud.className).toBe(layout);
  expect(status.textContent).toBe("");
  expect(document.activeElement).toBe(search);
});

test("cloud remains available and retains keyboard focus throughout sync", () => {
  const props = toolbarProps();
  const { rerender } = render(<Toolbar {...props} syncStatus={null} />);
  const cloud = screen.getByRole("button", { name: "Облако" });
  cloud.focus();

  for (const { kind, message } of statuses) {
    rerender(<Toolbar {...props} syncStatus={{ kind, message }} />);
    expect(document.activeElement).toBe(cloud);
    expect(cloud).toHaveProperty("disabled", false);
    fireEvent.click(cloud);
  }

  expect(props.onOpenCloud).toHaveBeenCalledTimes(statuses.length);
});
