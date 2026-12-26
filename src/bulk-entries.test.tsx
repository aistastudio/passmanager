// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";

import { EntryList } from "./components/EntryList";
import type { BulkControls } from "./lib/bulk";
import { createMockApi } from "./lib/mock";

afterEach(cleanup);

async function setup() {
  const api = createMockApi();
  const source = await api.vaultSnapshot("vault-personal");
  const target = await api.unlockVault("vault-work", "test");
  const onActiveChange = vi.fn();
  const onApply = vi.fn<BulkControls["onApply"]>().mockResolvedValue(undefined);
  const onSelect = vi.fn();
  const items = source.entries.slice(0, 2).map((entry) => ({
    entry, vaultId: source.vault.id, vaultName: source.vault.name,
  }));
  const bulk: BulkControls = {
    scope: "personal:root",
    source,
    targets: { [source.vault.id]: source, [target.vault.id]: target },
    disabled: false,
    onActiveChange,
    onApply,
  };
  const list = (nextBulk?: BulkControls) => (
    <EntryList
      title="List"
      items={items}
      selected={null}
      onSelect={onSelect}
      loading={false}
      showVault={false}
      canCreate={false}
      onCreate={vi.fn()}
      emptyTitle="Empty"
      emptyDescription=""
      bulk={nextBulk}
    />
  );
  const view = render(list(bulk));
  const openActions = () => {
    click("Выбрать несколько");
    items.forEach(({ entry }) => fireEvent.click(screen.getByRole("checkbox", { name: `Выбрать запись «${entry.title}»` })));
    click("Действия…");
  };
  return { view, list, items, source, target, bulk, openActions, onSelect, onActiveChange, onApply };
}

function click(name: string) {
  fireEvent.click(screen.getByRole("button", { name }));
}

test("bulk selection copies to an explicit unlocked target group and exits selection after applying", async () => {
  const { openActions, source, target, items, onSelect, onActiveChange, onApply } = await setup();
  openActions();
  expect(onSelect).not.toHaveBeenCalled();
  expect(onActiveChange).toHaveBeenLastCalledWith(true);
  const dialog = screen.getByRole("dialog");
  fireEvent.change(within(dialog).getByLabelText("Действие"), { target: { value: "copy" } });
  expect(within(dialog).getByRole("button", { name: "Применить" }).hasAttribute("disabled")).toBe(true);
  fireEvent.change(within(dialog).getByLabelText("Куда копировать"), { target: { value: target.vault.id } });
  expect(within(dialog).getByText(target.vault.path)).toBeTruthy();
  expect(within(dialog).getByText(/включая прежние пароли/)).toBeTruthy();
  fireEvent.change(within(dialog).getByLabelText("В какую группу"), { target: { value: target.root.id } });
  await act(async () => click("Применить"));
  expect(onApply).toHaveBeenCalledExactlyOnceWith({
    vaultId: source.vault.id,
    entryIds: items.map(({ entry }) => entry.id),
    action: { kind: "copy", targetVaultId: target.vault.id, groupId: target.root.id },
  });
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(onActiveChange).toHaveBeenLastCalledWith(false);
});

test("delete confirmation stays open after a failed apply and clears on a source scope change", async () => {
  const { view, list, items, source, bulk, openActions, onApply, onActiveChange } = await setup();
  openActions();
  const dialog = screen.getByRole("dialog");
  fireEvent.change(within(dialog).getByLabelText("Действие"), { target: { value: "delete" } });
  expect(within(dialog).getByText("Выбранные записи переместятся в корзину базы.")).toBeTruthy();
  expect(onApply).not.toHaveBeenCalled();
  onApply.mockRejectedValueOnce({ code: "stale", message: "mode changed" });
  await act(async () => click("В корзину"));
  expect(onApply).toHaveBeenCalledExactlyOnceWith({
    vaultId: source.vault.id,
    entryIds: items.map(({ entry }) => entry.id),
    action: { kind: "delete", permanent: false },
  });
  expect(within(dialog).getByRole("alert")).toBeTruthy();

  view.rerender(list({ ...bulk, scope: "different group" }));
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(screen.queryByRole("checkbox")).toBeNull();
  expect(onActiveChange).toHaveBeenLastCalledWith(false);
});

test("the browser mock keeps originals and their secrets when copying across vaults", async () => {
  const api = createMockApi();
  const source = await api.vaultSnapshot("vault-personal");
  const target = await api.unlockVault("vault-work", "test");
  const entry = source.entries.find((row) => row.id === "e-github")!;
  const sourceDetail = await api.entryDetail(source.vault.id, entry.id);
  const result = await api.applyBulk({
    vaultId: source.vault.id,
    entryIds: [entry.id],
    action: { kind: "copy", targetVaultId: target.vault.id, groupId: target.root.id },
  });
  const copied = result.entries.find((row) => row.title === entry.title)!;
  expect(copied.id).not.toBe(entry.id);
  const detail = await api.entryDetail(target.vault.id, copied.id);
  expect(detail.password).toBe(sourceDetail.password);
  expect(detail.attachments).toEqual(sourceDetail.attachments);
  expect(detail.history).toEqual(sourceDetail.history);
  expect(await api.entryDetail(source.vault.id, entry.id)).toEqual(sourceDetail);
});
