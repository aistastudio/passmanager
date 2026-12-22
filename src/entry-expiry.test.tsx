// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";

import { draftChanged, EntryEditor, type EditorDraft, type EditorState } from "./components/EntryEditor";
import { createMockApi } from "./lib/mock";
import type { EntryInput } from "./lib/types";

afterEach(cleanup);

const originalExpiry = new Date(2030, 0, 8, 0, 15, 12).getTime() / 1000;
const expiry = () => screen.getByLabelText("Срок действия записи") as HTMLInputElement;
const changeExpiry = (value: string) => fireEvent.change(expiry(), { target: { value } });
const click = (name: string) => fireEvent.click(screen.getByRole("button", { name }));

async function setup(expiresAt: number | null, create = false) {
  const mock = createMockApi();
  const vaultId = "vault-personal";
  const snapshot = await mock.vaultSnapshot(vaultId);
  const entry = await mock.entryDetail(vaultId, "e-mail");
  const state: EditorState = create
    ? { mode: "create", vaultId, groupId: snapshot.root.id }
    : { mode: "edit", vaultId, entry: { ...entry, expiresAt } };
  const draftRef = { current: null as EditorDraft | null };
  const onClose = vi.fn();
  const onSubmit = vi.fn(async (_input: EntryInput, _groupId: string) => null);
  const open = (restored: EditorDraft | null) =>
    render(
      <EntryEditor
        state={state}
        groups={snapshot.root}
        draftRef={draftRef}
        restored={restored}
        autoSave
        canSave
        onSubmit={onSubmit}
        onClose={onClose}
      />,
    );
  const view = open(null);
  return { view, open, onSubmit, onClose, draftRef };
}

test("the current local date is displayed and an unchanged date preserves the original exact time", async () => {
  const { onSubmit, draftRef } = await setup(originalExpiry);
  expect(expiry().value).toBe("2030-01-08");
  expect(draftChanged(draftRef.current)).toBe(false);
  changeExpiry("2031-07-14");
  expect(draftChanged(draftRef.current)).toBe(true);
  changeExpiry("2030-01-08");
  expect(draftChanged(draftRef.current)).toBe(false);
  fireEvent.change(screen.getByLabelText("Название"), { target: { value: "Почта 2" } });
  click("Сохранить");
  await waitFor(() => expect(onSubmit).toHaveBeenCalledOnce());
  expect(onSubmit.mock.calls[0][0]).not.toHaveProperty("expiresAt");
});

test.each([false, true])("a new expiry is saved at the local end of day (create=%s)", async (create) => {
  const { onSubmit } = await setup(null, create);
  expect(expiry().value).toBe("");
  if (create) fireEvent.change(screen.getByLabelText("Название"), { target: { value: "Тест" } });
  changeExpiry("2030-03-10");
  click(create ? "Создать" : "Сохранить");
  await waitFor(() => expect(onSubmit).toHaveBeenCalledOnce());
  expect(onSubmit.mock.calls[0][0].expiresAt).toBe(new Date(2030, 2, 11).getTime() / 1000 - 1);
});

test("removing the expiry is protected as an unsaved change and round-trips through the idle draft", async () => {
  const { onSubmit, onClose, draftRef, view, open } = await setup(originalExpiry);
  click("Убрать срок");
  expect(expiry().value).toBe("");
  expect(draftChanged(draftRef.current)).toBe(true);
  fireEvent.keyDown(document, { key: "Escape" });
  expect(onClose).not.toHaveBeenCalled();
  click("Продолжить редактирование");
  const restored = JSON.parse(JSON.stringify(draftRef.current)) as EditorDraft;
  view.unmount();
  expect(draftRef.current).toBeNull();
  open(restored);
  expect(expiry().value).toBe("");
  expect(draftChanged(draftRef.current)).toBe(true);
  click("Сохранить");
  await waitFor(() => expect(onSubmit).toHaveBeenCalledOnce());
  expect(onSubmit.mock.calls[0][0].expiresAt).toBeNull();
});

test("a draft from before the expiry editor opens unchanged with the saved expiry", async () => {
  const { draftRef, view, open, onClose } = await setup(originalExpiry);
  const restored = JSON.parse(JSON.stringify(draftRef.current)) as EditorDraft;
  delete restored.expiryDate;
  expect(draftChanged(restored)).toBe(false);
  view.unmount();
  open(restored);
  expect(expiry().value).toBe("2030-01-08");
  expect(draftChanged(draftRef.current)).toBe(false);
  fireEvent.keyDown(document, { key: "Escape" });
  expect(onClose).toHaveBeenCalledOnce();
});

test.each([undefined, "2031-07-14"])(
  "an incomplete date cannot remove the prior expiry or the date already edited in a draft (%s)",
  async (changedDate) => {
    const { onSubmit, draftRef, view, open } = await setup(originalExpiry);
    if (changedDate) changeExpiry(changedDate);

    // Native date controls report an empty value and badInput while a date is incomplete.
    const validity = vi.spyOn(expiry(), "validity", "get").mockReturnValue({ badInput: true } as ValidityState);
    changeExpiry("");
    expect(draftRef.current?.expiryDate).toBe(changedDate);
    click("Сохранить");
    expect(onSubmit).not.toHaveBeenCalled();
    expect(screen.getByText("Укажите допустимую дату")).toBeTruthy();

    const restored = JSON.parse(JSON.stringify(draftRef.current)) as EditorDraft;
    validity.mockRestore();
    view.unmount();
    open(restored);
    expect(expiry().value).toBe(changedDate ?? "2030-01-08");

    click("Сохранить");
    await waitFor(() => expect(onSubmit).toHaveBeenCalledOnce());
    if (changedDate) {
      expect(onSubmit.mock.calls[0][0].expiresAt).toBe(new Date(2031, 6, 15).getTime() / 1000 - 1);
    } else {
      expect(onSubmit.mock.calls[0][0]).not.toHaveProperty("expiresAt");
    }
  },
);
