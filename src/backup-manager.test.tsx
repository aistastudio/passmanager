// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { setLanguage } from "../i18n/language";
import { BackupManager } from "./components/BackupManager";
import { dialogs } from "./lib/api";
import { backups, type BackupPreview } from "./lib/backups";
import type { VaultInfo } from "./lib/types";

const vault: VaultInfo = {
  id: "vault",
  path: "/vault.kdbx",
  name: "Vault",
  locked: false,
  dirty: false,
  format: "KDBX4.1",
  canSave: true,
  needsUpgrade: false,
  missing: false,
  entryCount: 1,
  groupCount: 1,
};
const row = { id: "backup-id", createdAt: 1787068800, size: 8192 };
const preview = { titles: ["Old entry", null], entryCount: 2, groupCount: 1 };
const click = (name: string) => fireEvent.click(screen.getByRole("button", { name }));
const password = () => screen.getByLabelText("Мастер-пароль копии");

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  setLanguage("ru");
});

test("lists metadata and restores the verified backup to a user-selected new filename", async () => {
  vi.spyOn(backups, "list").mockResolvedValue([row]);
  const verify = vi.spyOn(backups, "preview").mockResolvedValue(preview);
  const restore = vi.spyOn(backups, "restore").mockResolvedValue(undefined);
  const save = vi.spyOn(dialogs, "pickSavePath").mockResolvedValueOnce(null).mockResolvedValue("/recovered.kdbx");
  render(<BackupManager vault={vault} onClose={vi.fn()} />);

  await screen.findByText(/8\.0 КБ/);
  expect(screen.queryByText("Old entry")).toBeNull();
  expect(screen.queryByRole("button", { name: "Восстановить в новый файл…" })).toBeNull();
  fireEvent.change(password(), { target: { value: "old password" } });
  click("Проверить и посмотреть");
  await screen.findByText("Old entry");
  expect(verify).toHaveBeenCalledExactlyOnceWith(vault.id, row.id, { password: "old password", keyFilePath: null });
  expect(screen.queryByLabelText("Мастер-пароль копии")).toBeNull();
  expect(screen.getByText("Без доступного заголовка")).toBeTruthy();

  click("Восстановить в новый файл…");
  await waitFor(() => expect(screen.getByRole("button", { name: "Восстановить в новый файл…" }).hasAttribute("disabled")).toBe(false));
  expect(restore).not.toHaveBeenCalled();
  click("Восстановить в новый файл…");
  await screen.findByText("Копия сохранена в /recovered.kdbx");
  expect(save).toHaveBeenLastCalledWith("/vault-restored.kdbx", true);
  expect(restore).toHaveBeenCalledExactlyOnceWith(
    vault.id, row.id, "/recovered.kdbx", { password: "old password", keyFilePath: null },
  );
  expect(screen.queryByText("Old entry")).toBeNull();
});

test("uses key-only credentials and keeps an overwrite error separate from a failed credential check", async () => {
  vi.spyOn(backups, "list").mockResolvedValue([row]);
  const verify = vi.spyOn(backups, "preview")
    .mockRejectedValueOnce({ code: "wrong_password", message: "do not show details" })
    .mockResolvedValue(preview);
  vi.spyOn(dialogs, "pickFile").mockResolvedValue("/backup.keyx");
  vi.spyOn(dialogs, "pickSavePath").mockResolvedValue("/vault.kdbx");
  vi.spyOn(backups, "restore").mockRejectedValue({ code: "backup_destination_exists" });
  render(<BackupManager vault={{ ...vault, locked: true }} onClose={vi.fn()} />);
  await screen.findByLabelText("Мастер-пароль копии");

  click("Выбрать ключ-файл");
  await screen.findByText("backup.keyx");
  click("Проверить и посмотреть");
  await screen.findByText("Не удалось открыть копию. Проверьте пароль и файл-ключ.");
  expect(screen.queryByText("do not show details")).toBeNull();
  expect(screen.queryByText("Old entry")).toBeNull();
  click("Проверить и посмотреть");
  await screen.findByText("Old entry");
  expect(verify).toHaveBeenLastCalledWith(vault.id, row.id, { password: null, keyFilePath: "/backup.keyx" });
  click("Восстановить в новый файл…");
  await screen.findByText("Файл уже существует. Выберите новое имя.");
  expect(screen.getByText("Old entry")).toBeTruthy();
});

test("locking the vault discards a pending preview and its credentials", async () => {
  vi.spyOn(backups, "list").mockResolvedValue([row]);
  let resolve!: (value: BackupPreview) => void;
  vi.spyOn(backups, "preview").mockImplementation(() => new Promise((done) => { resolve = done; }));
  const onClose = vi.fn();
  const view = render(<BackupManager vault={vault} onClose={onClose} />);
  fireEvent.change(await screen.findByLabelText("Мастер-пароль копии"), { target: { value: "old password" } });
  click("Проверить и посмотреть");
  view.rerender(<BackupManager vault={{ ...vault, locked: true }} onClose={onClose} />);
  await act(async () => resolve(preview));

  expect(screen.queryByText("Old entry")).toBeNull();
  expect(screen.queryByRole("button", { name: "Восстановить в новый файл…" })).toBeNull();
  expect((await screen.findByLabelText<HTMLInputElement>("Мастер-пароль копии")).value).toBe("");
});
