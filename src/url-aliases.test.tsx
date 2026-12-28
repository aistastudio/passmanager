// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";

import { draftChanged, EntryEditor, type EditorDraft, type EditorState } from "./components/EntryEditor";
import { createMockApi } from "./lib/mock";
import type { EntryInput } from "./lib/types";

afterEach(cleanup);

const click = (name: string) => fireEvent.click(screen.getByRole("button", { name }));
const website = (name: string) => screen.getByLabelText(name, { selector: "input" }) as HTMLInputElement;
const change = (name: string, value: string) => fireEvent.change(website(name), { target: { value } });

test("a new login keeps the prefilled primary URL and validates explicit aliases", async () => {
  const mock = createMockApi();
  const vaultId = "vault-personal";
  const { root } = await mock.vaultSnapshot(vaultId);
  const initialUrl = "https://example.test";
  const state: EditorState = { mode: "create", vaultId, groupId: root.id, initialUrl };
  const draftRef = { current: null as EditorDraft | null };
  const submit = vi.fn(async (input: EntryInput, groupId: string) => {
    await mock.createEntry(vaultId, groupId, input);
    return null;
  });
  render(
    <EntryEditor state={state} groups={root} draftRef={draftRef} restored={null} autoSave canSave onSubmit={submit}
      onClose={vi.fn()} />,
  );
  expect(website("Сайт").value).toBe(initialUrl);
  expect(draftChanged(draftRef.current)).toBe(false);
  change("Название", "Login with aliases");
  click("Добавить сайт");
  change("Дополнительный сайт 1", "http://auth.example.test");
  click("Создать");
  expect(screen.getByText("Введите полный HTTPS-адрес без логина, пароля и шаблонов")).toBeTruthy();
  expect(document.activeElement).toBe(website("Дополнительный сайт 1"));
  expect(submit).not.toHaveBeenCalled();

  change("Дополнительный сайт 1", "https://EXAMPLE.test:443/login");
  click("Создать");
  expect(screen.getByText("Каждый сайт должен иметь свой домен или порт")).toBeTruthy();
  expect(submit).not.toHaveBeenCalled();

  const url = "https://auth.example.test:8443/login";
  change("Дополнительный сайт 1", url);
  click("Создать");
  await waitFor(() => expect(submit).toHaveBeenCalledOnce());
  const created = (await mock.vaultSnapshot(vaultId)).entries.find((entry) => entry.title === "Login with aliases")!;
  expect(await mock.entryDetail(vaultId, created.id)).toMatchObject({ url: initialUrl, urlAliases: [url] });
  expect((await mock.searchEntries("AUTH.EXAMPLE.TEST:8443")).map((hit) => hit.entry.id)).toEqual([created.id]);
});

test.each(["login", "note"])("removing the last alias survives draft recovery and saving as %s", async (kind) => {
  const mock = createMockApi();
  const vaultId = "vault-personal";
  const { root } = await mock.vaultSnapshot(vaultId);
  const url = "https://one.example.test";
  const entry = await mock.createEntry(vaultId, root.id, {
    title: "Test login", username: "user", password: "example",
    url, urlAliases: ["https://two.example.test/login"], kind: "login",
    notes: "", totp: null, tags: [], customFields: [],
  });
  const state: EditorState = { mode: "edit", vaultId, entry };
  const draftRef = { current: null as EditorDraft | null };
  const submit = vi.fn(async (input: EntryInput) => {
    await mock.updateEntry(vaultId, entry.id, input);
    return null;
  });
  const open = (restored: EditorDraft | null) => render(
    <EntryEditor state={state} groups={root} draftRef={draftRef} restored={restored} autoSave canSave onSubmit={submit}
      onClose={vi.fn()} />,
  );
  const view = open(null);
  expect(draftChanged(draftRef.current)).toBe(false);
  expect(website("Дополнительный сайт 1").value).toBe("https://two.example.test/login");
  click("Удалить дополнительный сайт 1");
  expect(draftChanged(draftRef.current)).toBe(true);

  const draft: EditorDraft = JSON.parse(JSON.stringify(draftRef.current));
  view.unmount();
  open(draft);
  expect(screen.queryByLabelText("Дополнительный сайт 1")).toBeNull();
  expect(draftChanged(draftRef.current)).toBe(true);
  if (kind === "note") fireEvent.click(screen.getByRole("radio", { name: /Заметка/ }));
  click("Сохранить");
  await waitFor(() => expect(submit).toHaveBeenCalledOnce());
  expect(submit.mock.calls[0][0]).toMatchObject({ kind, urlAliases: [] });
  const saved = await mock.entryDetail(vaultId, entry.id);
  expect(saved.url).toBe(url);
  expect(saved.urlAliases).toBeUndefined();
  const { urlAliases: _removed, ...input } = submit.mock.calls[0][0];
  await mock.updateEntry(vaultId, entry.id, { ...input, kind: "login" });
  expect((await mock.entryDetail(vaultId, entry.id)).urlAliases).toBeUndefined();
  expect(await mock.searchEntries("two.example.test")).toEqual([]);
});
