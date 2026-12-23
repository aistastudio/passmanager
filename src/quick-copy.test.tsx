// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { useState } from "react";
import { afterEach, expect, test, vi } from "vitest";

import { EntryList, type ListItem } from "./components/EntryList";
import type { EntrySummary } from "./lib/types";

afterEach(cleanup);

const login: EntrySummary = {
  id: "login",
  kind: "login",
  groupId: "group",
  groupPath: ["Группа"],
  title: "Почта",
  username: "mail-user",
  url: "mail.example.test",
  tags: [],
  hasTotp: true,
  attachmentCount: 0,
  modified: null,
  expired: false,
  favorite: true,
  hasPassword: true,
};
const server: EntrySummary = {
  ...login,
  id: "server",
  kind: "server",
  title: "Сервер",
  username: "primary-user",
  accessCount: 2,
  url: "server.example.test",
};
const loginHit: ListItem = { entry: login, vaultId: "personal", vaultName: "Личное" };
const serverHit: ListItem = { entry: server, vaultId: "personal", vaultName: "Личное" };
const accessOne: ListItem = {
  ...serverHit,
  access: {
    id: "1",
    username: "admin",
    protocol: "SSH",
    port: "22",
    address: "server.example.test",
    hasPassword: false,
    hasTotp: true,
  },
};
const accessTwo: ListItem = {
  ...serverHit,
  access: { id: "2", username: "guest", protocol: "SSH", port: "2222", hasPassword: true, hasTotp: false },
};

const baseProps = {
  title: "Результаты поиска",
  selected: null,
  loading: false,
  showVault: true,
  isSearch: true,
  canCreate: false,
  onCreate: () => {},
  emptyTitle: "Ничего не найдено",
  emptyDescription: "Измените запрос",
};

test("quick copy identifies each source and offers only fields from the actual result", () => {
  const onQuickCopy = vi.fn();
  const onSelect = vi.fn();
  render(
    <EntryList
      {...baseProps}
      items={[loginHit, serverHit, accessOne, accessTwo]}
      onSelect={onSelect}
      onQuickCopy={onQuickCopy}
    />,
  );

  const results = screen.getAllByRole("listitem");
  expect(within(results[0]).getByRole("img", { name: "В избранном" })).toBeTruthy();
  expect(within(results[1]).queryByRole("button", { name: /Быстрое копирование/ })).toBeNull();

  const loginTrigger = within(results[0]).getByRole("button", {
    name: "Быстрое копирование",
    description: "Почта · Личное",
  });
  expect(loginTrigger.getAttribute("title")).toBe("Быстрое копирование · Почта · Личное");
  fireEvent.click(loginTrigger);
  const loginMenu = screen.getByRole("menu", { name: /Почта Личное/ });
  expect(within(loginMenu).getByRole("menuitem", { name: "Копировать логин" })).toBeTruthy();
  expect(within(loginMenu).getByRole("menuitem", { name: "Копировать TOTP" })).toBeTruthy();
  fireEvent.click(within(loginMenu).getByRole("menuitem", { name: "Копировать пароль" }));
  expect(onQuickCopy).toHaveBeenLastCalledWith(loginHit, "password");
  expect(screen.queryByRole("menu")).toBeNull();
  expect(document.activeElement).toBe(loginTrigger);

  const firstTrigger = within(results[2]).getByRole("button", {
    name: "Быстрое копирование",
    description: /Сервер · admin · SSH 22/,
  });
  fireEvent.click(firstTrigger);
  const firstMenu = screen.getByRole("menu", { name: /Сервер admin · SSH 22 · server.example.test Личное/ });
  expect(within(firstMenu).queryByRole("menuitem", { name: "Копировать пароль" })).toBeNull();
  fireEvent.click(within(firstMenu).getByRole("menuitem", { name: "Копировать TOTP" }));
  expect(onQuickCopy).toHaveBeenLastCalledWith(accessOne, "totp");

  const secondTrigger = within(results[3]).getByRole("button", {
    name: "Быстрое копирование",
    description: /Сервер · guest/,
  });
  fireEvent.click(secondTrigger);
  const secondMenu = screen.getByRole("menu");
  expect(within(secondMenu).queryByRole("menuitem", { name: "Копировать TOTP" })).toBeNull();
  fireEvent.click(within(secondMenu).getByRole("menuitem", { name: "Копировать логин" }));
  expect(onQuickCopy).toHaveBeenLastCalledWith(accessTwo, "username");
  expect(onSelect).not.toHaveBeenCalled();
  expect(onQuickCopy).toHaveBeenCalledTimes(3);
});

test("quick copy keyboard commands return focus without disturbing row navigation", () => {
  const onQuickCopy = vi.fn();
  const onSelect = vi.fn();
  function ListHarness() {
    const [selected, setSelected] = useState({
      vaultId: loginHit.vaultId,
      entryId: login.id,
      accessId: undefined as string | undefined,
    });
    return (
      <EntryList
        {...baseProps}
        selected={selected}
        items={[loginHit, accessOne, accessTwo]}
        onQuickCopy={onQuickCopy}
        onSelect={(item) => {
          onSelect(item);
          setSelected({ vaultId: item.vaultId, entryId: item.entry.id, accessId: item.access?.id });
        }}
      />
    );
  }
  render(<ListHarness />);
  const rows = screen.getAllByRole("listitem");
  const firstRow = within(rows[0]).getByRole("button", { name: /Почта.*mail-user/ });
  const secondRow = within(rows[1]).getByRole("button", { name: /Сервер.*admin/ });
  const trigger = within(rows[1]).getByRole("button", { name: /Быстрое копирование/ });
  firstRow.focus();
  fireEvent.keyDown(firstRow, { key: "ArrowDown" });
  expect(document.activeElement).toBe(secondRow);
  expect(onSelect).toHaveBeenLastCalledWith(accessOne);

  trigger.focus();
  fireEvent.keyDown(trigger, { key: "ArrowDown" });
  const menu = screen.getByRole("menu");
  const username = within(menu).getByRole("menuitem", { name: "Копировать логин" });
  const totp = within(menu).getByRole("menuitem", { name: "Копировать TOTP" });
  expect(document.activeElement).toBe(username);
  expect(trigger.getAttribute("aria-expanded")).toBe("true");
  fireEvent.keyDown(username, { key: "ArrowDown" });
  expect(document.activeElement).toBe(totp);
  fireEvent.keyDown(totp, { key: "Escape" });
  expect(screen.queryByRole("menu")).toBeNull();
  expect(document.activeElement).toBe(trigger);
  expect(trigger.getAttribute("aria-expanded")).toBe("false");
  expect(onSelect).toHaveBeenCalledTimes(1);
  expect(onQuickCopy).not.toHaveBeenCalled();

  fireEvent.click(trigger);
  act(() => firstRow.focus());
  expect(screen.queryByRole("menu")).toBeNull();
  expect(document.activeElement).toBe(firstRow);
});

test("quick copy is available only in search and cannot execute when disabled", () => {
  const onQuickCopy = vi.fn();
  const props = { ...baseProps, items: [loginHit], onSelect: vi.fn(), onQuickCopy };
  const { rerender } = render(<EntryList {...props} isSearch={false} />);
  expect(screen.queryByRole("button", { name: /Быстрое копирование/ })).toBeNull();

  rerender(<EntryList {...props} />);
  const trigger = screen.getByRole("button", { name: /Быстрое копирование/ });
  fireEvent.click(trigger);
  expect(screen.getByRole("menu")).toBeTruthy();
  rerender(<EntryList {...props} quickCopyDisabled />);
  expect(screen.queryByRole("menu")).toBeNull();
  expect(trigger).toHaveProperty("disabled", true);
  fireEvent.click(trigger);
  expect(screen.queryByRole("menu")).toBeNull();
  expect(onQuickCopy).not.toHaveBeenCalled();

  rerender(
    <EntryList
      {...props}
      items={[{ ...loginHit, entry: { ...login, username: "", hasPassword: false, hasTotp: false } }]}
    />,
  );
  expect(screen.queryByRole("button", { name: /Быстрое копирование/ })).toBeNull();
});

test("подпись показывает папку в одной базе и название базы в поиске", () => {
  const items = [{ ...loginHit, entry: { ...login, groupPath: ["Работа", "Почтовые ящики"] } }];
  const props = { ...baseProps, items, onSelect: vi.fn() };
  const { rerender } = render(<EntryList {...props} showVault={false} isSearch={false} />);
  expect(screen.getByText("Почтовые ящики").title).toBe("Личное / Работа / Почтовые ящики");
  rerender(<EntryList {...props} />);
  expect(screen.getByText("Личное").title).toBe("Личное / Работа / Почтовые ящики");
});
