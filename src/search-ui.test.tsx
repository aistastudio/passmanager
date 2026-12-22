// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { useRef, useState } from "react";
import { afterEach, expect, test, vi } from "vitest";

import { EntryList, type ListItem } from "./components/EntryList";
import { Toolbar } from "./components/Toolbar";
import type { EntrySummary, SearchFilters, VaultInfo } from "./lib/types";

afterEach(cleanup);

function vault(id: string, name: string, locked = false): VaultInfo {
  return {
    id,
    name,
    locked,
    path: `${id}.kdbx`,
    dirty: false,
    format: "KDBX 4.1",
    canSave: true,
    needsUpgrade: false,
    missing: false,
    entryCount: null,
    groupCount: null,
  };
}

const personal = vault("personal", "Личное");
const locked = vault("locked", "Закрытая", true);
const noop = () => {};
const defaultVaults = [personal, locked];
const defaultTags = ["работа", "веб"];

function FilterHarness({
  onChange,
  vaults = defaultVaults,
  tags = defaultTags,
}: {
  onChange: (filters: SearchFilters) => void;
  vaults?: VaultInfo[];
  tags?: string[];
}) {
  const [query, setQuery] = useState("");
  const [filters, setFilters] = useState<SearchFilters>({});
  return (
    <Toolbar
      query={query}
      onQueryChange={setQuery}
      searchRef={useRef<HTMLInputElement>(null)}
      searching={false}
      filters={filters}
      onFiltersChange={(next) => {
        setFilters(next);
        onChange(next);
      }}
      vaults={vaults}
      tags={tags}
      onAddVaults={noop}
      onCreateVault={noop}
      onOpenTotp={noop}
      onOpenCloud={noop}
      onOpenSettings={noop}
      onLockAll={noop}
      canLockAll={true}
      theme="light"
      onCycleTheme={noop}
    />
  );
}

function openFilters() {
  fireEvent.click(screen.getByRole("button", { name: /^Фильтры/ }));
  return screen.getByRole("form", { name: "Фильтры поиска" });
}

function changeField(form: HTMLElement, name: string, value: string) {
  fireEvent.change(within(form).getByLabelText(name), { target: { value } });
}

test("filter-only search supports combining, removing and resetting filters", () => {
  const onChange = vi.fn();
  render(<FilterHarness onChange={onChange} />);
  const panel = openFilters();
  expect(document.activeElement).toBe(within(panel).getByLabelText("База"));
  expect(within(panel).queryByRole("option", { name: "Закрытая" })).toBeNull();
  changeField(panel, "База", "personal");
  changeField(panel, "Тип записи", "server");
  changeField(panel, "Тег", "работа");
  changeField(panel, "Протокол", "SSH");
  changeField(panel, "Срок действия", "soon");
  expect(onChange).not.toHaveBeenCalled();

  fireEvent.click(within(panel).getByRole("button", { name: "Применить" }));
  expect(onChange).toHaveBeenLastCalledWith({
    vaultId: "personal", kind: "server", tag: "работа", protocol: "SSH", expiry: "soon",
  });
  expect((screen.getByRole("searchbox") as HTMLInputElement).value).toBe("");
  const button = screen.getByRole("button", { name: "Фильтры (5)" });
  expect(document.activeElement).toBe(button);
  expect(button.getAttribute("aria-expanded")).toBe("false");
  const chips = screen.getByRole("group", { name: "Активные фильтры поиска" });
  expect(within(chips).getByRole("button", { name: "Снять фильтр База: Личное" })).toBeTruthy();
  fireEvent.click(within(chips).getByRole("button", { name: "Снять фильтр Протокол: SSH" }));
  expect(onChange).toHaveBeenLastCalledWith({ vaultId: "personal", kind: "server", tag: "работа", expiry: "soon" });
  expect(screen.getByRole("button", { name: "Фильтры (4)" })).toBeTruthy();

  const reopened = openFilters();
  fireEvent.click(within(reopened).getByRole("button", { name: "Сбросить" }));
  expect((within(reopened).getByLabelText("База") as HTMLSelectElement).value).toBe("");
  fireEvent.click(within(reopened).getByRole("button", { name: "Применить" }));
  expect(onChange).toHaveBeenLastCalledWith({});
  expect(screen.queryByRole("group", { name: "Активные фильтры поиска" })).toBeNull();
});

test("Escape discards the draft and returning to search closes the filter panel", () => {
  const onChange = vi.fn();
  render(<FilterHarness onChange={onChange} />);
  const search = screen.getByRole("searchbox");
  fireEvent.change(search, { target: { value: "site" } });
  const panel = openFilters();
  changeField(panel, "Протокол", "RDP");
  fireEvent.keyDown(within(panel).getByLabelText("Протокол"), { key: "Escape" });
  expect(screen.queryByRole("form", { name: "Фильтры поиска" })).toBeNull();
  expect(document.activeElement).toBe(screen.getByRole("button", { name: "Фильтры" }));
  expect(onChange).not.toHaveBeenCalled();
  expect((search as HTMLInputElement).value).toBe("site");

  const nextPanel = openFilters();
  expect((within(nextPanel).getByLabelText("Протокол") as HTMLSelectElement).value).toBe("");
  act(() => search.focus());
  expect(screen.queryByRole("form", { name: "Фильтры поиска" })).toBeNull();
  expect(document.activeElement).toBe(search);
});

test("locked vaults and their tags disappear even from an open filter draft", () => {
  const onChange = vi.fn();
  const { rerender } = render(<FilterHarness onChange={onChange} />);
  const panel = openFilters();
  changeField(panel, "База", "personal");
  changeField(panel, "Тег", "работа");
  rerender(<FilterHarness onChange={onChange} vaults={[{ ...personal, locked: true }]} tags={[]} />);
  expect(screen.queryByRole("option", { name: "Личное" })).toBeNull();
  expect(screen.queryByRole("option", { name: "работа" })).toBeNull();
  expect((within(panel).getByLabelText("База") as HTMLSelectElement).value).toBe("");
  expect((within(panel).getByLabelText("Тег") as HTMLSelectElement).value).toBe("");
  fireEvent.click(within(panel).getByRole("button", { name: "Применить" }));
  expect(onChange).toHaveBeenLastCalledWith({});
});

const host: EntrySummary = {
  id: "host",
  kind: "server",
  title: "Тестовый сервер",
  username: "main-user",
  url: "example.test",
  tags: [],
  groupId: "group",
  groupPath: ["Группа"],
  hasTotp: false,
  accessCount: 2,
  attachmentCount: 0,
  modified: null,
  expired: false,
};

const accessOne: ListItem = {
  vaultId: "personal",
  vaultName: "Личное",
  entry: host,
  access: { id: "1", username: "first-match", protocol: "SSH", port: "22" },
};
const accessTwo: ListItem = {
  ...accessOne,
  access: {
    id: "2", username: "second-match", protocol: "HTTPS", port: "8443", address: "private.example.test",
    role: "admin", environment: "test",
  },
};
const baseListProps = {
  title: "Результаты поиска",
  loading: false,
  showVault: true,
  isSearch: true,
  canCreate: false,
  onCreate: noop,
  emptyTitle: "Ничего не найдено",
  emptyDescription: "Измените запрос",
};

test("host search matches show their own access and keep keyboard selection distinct", () => {
  const onSelect = vi.fn();
  function ListHarness() {
    const [selected, setSelected] = useState({ vaultId: "personal", entryId: host.id, accessId: "2" });
    return (
      <EntryList
        {...baseListProps}
        items={[accessOne, accessTwo]}
        selected={selected}
        onSelect={(item) => {
          onSelect(item);
          setSelected({ vaultId: item.vaultId, entryId: item.entry.id, accessId: item.access!.id });
        }}
      />
    );
  }
  render(<ListHarness />);
  const first = screen.getByRole("button", { name: /first-match/ });
  const second = screen.getByRole("button", { name: /second-match/ });
  expect(within(second).queryByText("main-user")).toBeNull();
  expect(within(second).getByText("HTTPS · 8443")).toBeTruthy();
  expect(within(second).getByText("private.example.test")).toBeTruthy();
  expect(within(second).getByText("Личное")).toBeTruthy();
  expect(within(first).getByText("example.test")).toBeTruthy();
  expect(first.getAttribute("aria-current")).toBeNull();
  expect(second.getAttribute("aria-current")).toBe("true");

  second.focus();
  fireEvent.keyDown(second, { key: "ArrowUp" });
  expect(onSelect).toHaveBeenLastCalledWith(accessOne);
  expect(document.activeElement).toBe(first);
  expect(first.getAttribute("aria-current")).toBe("true");
  fireEvent.keyDown(first, { key: "ArrowDown" });
  expect(onSelect).toHaveBeenLastCalledWith(accessTwo);
  expect(document.activeElement).toBe(second);
  expect(second.getAttribute("aria-current")).toBe("true");

  fireEvent.click(first);
  expect(onSelect).toHaveBeenLastCalledWith(accessOne);
});

test("the 300-result limit is indicated only for search results", () => {
  const items = Array.from({ length: 300 }, (_, index) => ({
    ...accessOne, entry: { ...host, id: `host-${index}` },
  }));
  const { rerender } = render(<EntryList {...baseListProps} items={items} selected={null} onSelect={noop} />);
  expect(screen.getByText(/лимит поиска/)).toBeTruthy();
  rerender(<EntryList {...baseListProps} isSearch={false} items={items} selected={null} onSelect={noop} />);
  expect(screen.queryByText(/лимит поиска/)).toBeNull();
  expect(screen.getByText("300 записей")).toBeTruthy();
});
