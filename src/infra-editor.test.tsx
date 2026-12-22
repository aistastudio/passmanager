// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { draftChanged, EntryEditor, type EditorDraft, type EditorState } from "./components/EntryEditor";
import { accountError, deviceFields, isDeviceField, isDeviceSecret, readDevice } from "./lib/device";
import type { CustomField, EntryDetail, EntryInput, GroupDto } from "./lib/types";

const group: GroupDto = {
  id: "root",
  name: "Корень",
  notes: null,
  isRecycleBin: false,
  entryCount: 1,
  children: [],
};
const field = (key: string, value: string, protectedField = false): CustomField => ({
  key: `Passmanager.${key}`,
  value,
  protected: protectedField,
});
const firstTotp = "JBSWY3DPEHPK3PXP";
const secondTotp = "otpauth://totp/example?secret=GEZDGNBVGY3TQOJQ";

const entry: EntryDetail = {
  id: "router",
  kind: "server",
  title: "Router",
  url: "192.0.2.1",
  username: "admin",
  password: "admin-pass",
  groupId: "root",
  groupPath: [],
  inRecycleBin: false,
  notes: "",
  totp: "GEZDGNBVGY3TQOJQ",
  tags: [],
  customFields: [
    field("DeviceType", "Сервер"),
    field("Access.1.Totp", firstTotp, true),
    field("Address.1", "extra.example.com"),
    field("Address.2", "private.example.com", true),
    field("Access.2.Username", "deploy"),
    field("Access.2.Password", "deploy-pass", true),
    field("Access.2.Address", "private.example.com", true),
    field("Access.2.Role", "Operator", true),
    field("Access.2.Environment", "Production"),
    field("Access.2.RotateAt", "2027-01-03"),
    field("Access.2.Totp", secondTotp),
  ],
  attachments: [],
  history: [],
  created: null,
  modified: null,
  expiresAt: null,
  expired: false,
};

function openEditor(
  state: EditorState = { mode: "edit", vaultId: "vault", entry, accessId: "2" },
  restored: EditorDraft | null = null,
) {
  const draftRef = { current: null as EditorDraft | null };
  const onClose = vi.fn();
  const onSubmit = vi.fn(async (_input: EntryInput, _groupId: string) => null);
  const view = render(
    <EntryEditor
      state={state}
      draftRef={draftRef}
      restored={restored}
      groups={group}
      autoSave
      canSave
      onClose={onClose}
      onSubmit={onSubmit}
    />,
  );
  return { ...view, draftRef, onClose, onSubmit };
}
const dialog = () => within(screen.getByRole("dialog"));
const input = (name: string) => dialog().getByLabelText<HTMLInputElement>(name, { selector: "input,select" });
const change = (name: string, value: string) => fireEvent.change(input(name), { target: { value } });
const click = (name: string | RegExp) => fireEvent.click(dialog().getByRole("button", { name }));
const escape = () => fireEvent.keyDown(document, { key: "Escape" });

afterEach(cleanup);

test("reads legacy credentials and serializes sparse address and access numbers with their original protection", () => {
  const basic = readDevice("root", "legacy", []);
  expect(basic.addresses).toEqual([]);
  expect(basic.accounts[0]).toMatchObject({
    username: "root",
    password: "legacy",
    address: "",
    role: "",
    environment: "",
    totp: "",
    rotateAt: "",
  });
  const device = readDevice("root", "legacy", [
    field("Address.10", "vpn.example.com", true),
    field("Address.2", "router"),
    field("Access.9.Username", "ops"),
    field("Access.9.Password", "another-password"),
    field("Access.9.Address", "vpn.example.com"),
    field("Access.9.Role", "Operator", true),
    field("Access.9.Totp", firstTotp),
  ]);
  expect(device.addresses).toEqual(["router", "vpn.example.com"]);
  expect(device.accounts.map((account) => account.id)).toEqual(["1", "9"]);
  const serialized = deviceFields(device);
  expect(serialized).toContainEqual(field("Address.2", "vpn.example.com", true));
  expect(serialized).toContainEqual(field("Access.2.Address", "vpn.example.com", true));
  expect(serialized).toContainEqual(field("Access.2.Role", "Operator", true));
  expect(serialized).toContainEqual(field("Access.2.Totp", firstTotp, true));
  expect(isDeviceField("Passmanager.Address.2")).toBe(true);
  expect(isDeviceSecret("Passmanager.Access.2.Totp")).toBe(true);
  expect(accountError({ ...basic.accounts[0], rotateAt: "2027-02-29" })).toContain("дату");
});

test("opens the searched account and keeps account TOTP separate from the device and hidden between tabs", () => {
  const { draftRef, onSubmit } = openEditor();
  const totpInput = () => input("TOTP пользователя");
  expect(input("Логин").value).toBe("deploy");
  expect(input("Роль").getAttribute("type")).toBe("password");
  expect(totpInput().value).toBe(secondTotp);
  expect(totpInput().type).toBe("password");
  expect(input("TOTP устройства").value).toBe(entry.totp);
  click("Показать totp пользователя");
  expect(totpInput().type).toBe("text");
  click(/admin.*SSH/);
  expect(totpInput().value).toBe(firstTotp);
  expect(totpInput().type).toBe("password");
  click(/deploy.*SSH/);
  expect(totpInput().type).toBe("password");
  click("Показать totp пользователя");
  fireEvent.blur(window);
  expect(totpInput().type).toBe("password");
  expect(draftChanged(draftRef.current)).toBe(false);
  change("Дата ротации", "2027-02-03");
  change("Роль", "Read only");
  click("Сохранить");
  expect(onSubmit).toHaveBeenCalledOnce();
  const saved = onSubmit.mock.calls[0][0];
  expect(saved).toMatchObject({ url: entry.url, username: entry.username, password: entry.password, totp: entry.totp });
  expect(saved.customFields).toContainEqual(field("Access.1.Totp", firstTotp, true));
  expect(saved.customFields).toContainEqual(field("Access.2.Totp", secondTotp, true));
  expect(saved.customFields).toContainEqual(field("Access.2.Role", "Read only", true));
  expect(saved.customFields).toContainEqual(field("Access.2.RotateAt", "2027-02-03"));
});

test("blocks deletion and renaming of a bound address and preserves protected flags after renumbering", () => {
  const { onSubmit } = openEditor();
  const protectedAddress = input("Дополнительный адрес 2");
  const remove = dialog().getByRole<HTMLButtonElement>("button", { name: "Удалить адрес 2" });
  expect(protectedAddress.readOnly).toBe(true);
  expect(remove.disabled).toBe(true);
  change("Дополнительный адрес 2", "another.example.com");
  expect(protectedAddress.value).toBe("private.example.com");
  click("Удалить адрес 1");
  expect(input("Дополнительный адрес 1").type).toBe("password");
  expect(input("Дополнительный адрес 1").value).toBe("private.example.com");
  click("Показать адрес подключения");
  change("Адрес подключения", "");
  expect(input("Дополнительный адрес 1").readOnly).toBe(false);
  change("Дополнительный адрес 1", "private2.example.com");
  click("Добавить пользователя");
  change("Логин", "new-user");
  change("Пароль", "new-pass");
  change("Адрес подключения", "private2.example.com");
  click("Сохранить");
  const saved = onSubmit.mock.calls[0][0];
  expect(saved.customFields).toContainEqual(field("Address.1", "private2.example.com", true));
  expect(saved.customFields).toContainEqual(field("Access.3.Address", "private2.example.com", true));
});

test("a draft with new infrastructure data triggers close and type-change protection and restores independently", () => {
  const state: EditorState = { mode: "edit", vaultId: "vault", entry: { ...entry, customFields: [] } };
  const first = openEditor(state);
  click("Добавить адрес");
  change("Дополнительный адрес 1", "example.com");
  expect(draftChanged(first.draftRef.current)).toBe(true);
  escape();
  expect(first.onClose).not.toHaveBeenCalled();
  click("Продолжить редактирование");
  fireEvent.click(dialog().getByRole("radio", { name: /^Логин/ }));
  expect(dialog().getByRole("button", { name: "Сменить тип" })).toBeTruthy();
  click("Отмена смены типа");
  change("Адрес подключения", "example.com");
  change("TOTP пользователя", firstTotp);
  change("Дата ротации", "2027-03-04");
  click("Показать totp пользователя");
  const restored = JSON.parse(JSON.stringify(first.draftRef.current)) as EditorDraft;
  first.unmount();
  const reopened = openEditor(state, restored);
  expect(input("Дополнительный адрес 1").value).toBe("example.com");
  expect(input("Адрес подключения").value).toBe("example.com");
  expect(input("TOTP пользователя").type).toBe("password");
  expect(input("TOTP пользователя").value).toBe(firstTotp);
  expect(input("Дата ротации").value).toBe("2027-03-04");
  expect(draftChanged(reopened.draftRef.current)).toBe(true);
  click("Сохранить");
  expect(reopened.onSubmit.mock.calls[0][0].customFields).toContainEqual(field("Access.1.Totp", firstTotp, true));
});

test("validates addresses, account TOTP and missing references before submit", () => {
  const { onSubmit } = openEditor();
  click("Добавить адрес");
  change("Дополнительный адрес 3", "ssh://admin:pw@router");
  change("TOTP пользователя", "not a base32 secret!");
  click("Сохранить");
  expect(dialog().getByText(/без логина, пароля и пути/)).toBeTruthy();
  expect(dialog().getByText(/секрет в формате Base32/)).toBeTruthy();
  expect(onSubmit).not.toHaveBeenCalled();
  change("Дополнительный адрес 3", entry.url);
  change("TOTP пользователя", secondTotp);
  click("Сохранить");
  expect(dialog().getByText("Адреса устройства должны различаться")).toBeTruthy();
  click("Удалить адрес 3");
  click("Сохранить");
  expect(onSubmit).toHaveBeenCalledOnce();
  const device = readDevice(entry.username, entry.password, entry.customFields);
  expect(accountError({ ...device.accounts[1], address: "missing" }, device.addresses)).toContain("из списка");
});

test("imported primary access shadow credentials remain separate protected custom fields", () => {
  const shadowUsername = field("Access.1.Username", "another-user", true);
  const shadowPassword = field("Access.1.Password", "another-secret");
  const record = { ...entry, customFields: [shadowUsername, shadowPassword, ...entry.customFields] };
  const { onSubmit } = openEditor({ mode: "edit", vaultId: "vault", entry: record });
  expect(isDeviceField(shadowUsername.key)).toBe(false);
  expect(isDeviceField(shadowPassword.key)).toBe(false);
  expect(input("Логин").value).toBe(entry.username);
  expect(input("Логин").type).toBe("text");
  expect(input("Пароль").value).toBe(entry.password);
  expect(input("Значение поля 1").type).toBe("password");
  expect(input("Значение поля 2").type).toBe("password");
  change("Название", "Другой заголовок");
  click("Сохранить");
  const saved = onSubmit.mock.calls[0][0];
  expect(saved).toMatchObject({ username: entry.username, password: entry.password });
  expect(saved.customFields).toContainEqual(shadowUsername);
  expect(saved.customFields).toContainEqual({ ...shadowPassword, protected: true });
});

test("protected device type and protocol require explicit disclosure, and new accounts inherit their metadata protection", () => {
  const record = {
    ...entry,
    customFields: [
      ...entry.customFields.filter((row) => row.key !== "Passmanager.DeviceType"),
      field("DeviceType", "Private type", true),
      field("Access.2.Protocol", "Private protocol", true),
      field("Access.2.Port", "1234", true),
    ],
  };
  const { onSubmit } = openEditor({ mode: "edit", vaultId: "vault", entry: record, accessId: "2" });
  expect(input("Устройство").type).toBe("password");
  expect(input("Протокол").type).toBe("password");
  expect(dialog().queryByText("Private type")).toBeNull();
  expect(dialog().queryByText("Private protocol")).toBeNull();
  click("Показать устройство");
  expect(input("Устройство").value).toBe("Private type");
  expect(dialog().getByRole("option", { name: "Private type" })).toBeTruthy();
  fireEvent.blur(window);
  expect(input("Устройство").type).toBe("password");
  click("Показать протокол");
  expect(input("Протокол").value).toBe("Private protocol");
  click(/admin.*SSH/);
  click("deploy");
  expect(input("Протокол").type).toBe("password");
  click("Добавить пользователя");
  expect(input("Протокол").type).toBe("password");
  expect(input("Порт").type).toBe("password");
  change("Логин", "new-user");
  change("Пароль", "new-pass");
  click("Сохранить");
  const saved = onSubmit.mock.calls[0][0];
  expect(saved.customFields).toContainEqual(field("DeviceType", "Private type", true));
  expect(saved.customFields).toContainEqual(field("Access.2.Protocol", "Private protocol", true));
  expect(saved.customFields).toContainEqual(field("Access.3.Protocol", "Private protocol", true));
  expect(saved.customFields).toContainEqual(field("Access.3.Port", "1234", true));
});

test("case-insensitive TOTP aliases follow their access when sparse numbers are normalized", () => {
  const record = {
    ...entry,
    customFields: [
      ...entry.customFields,
      field("Access.4.Username", "third-user"),
      field("Access.4.Password", "third-password"),
      field("Access.4.TOTP", firstTotp),
      field("access.4.totp", firstTotp),
    ],
  };
  const { onSubmit } = openEditor({ mode: "edit", vaultId: "vault", entry: record, accessId: "4" });
  expect(input("TOTP пользователя").value).toBe(firstTotp);
  expect(dialog().queryByLabelText("Значение поля 1")).toBeNull();
  change("Название", "Другой заголовок");
  click("Сохранить");
  const saved = onSubmit.mock.calls[0][0];
  expect(saved.customFields).toContainEqual(field("Access.3.Totp", firstTotp, true));
  expect(saved.customFields.filter((row) => /access\.3\.totp$/i.test(row.key))).toHaveLength(1);
  expect(saved.customFields.some((row) => /access\.4\./i.test(row.key))).toBe(false);
});

test("different TOTP aliases cannot silently overwrite one another during editing", () => {
  const record = {
    ...entry,
    customFields: [
      ...entry.customFields,
      field("Access.1.TOTP", secondTotp),
      { key: "Bank", value: "Bank name", protected: false },
    ],
  };
  const { onSubmit } = openEditor({ mode: "edit", vaultId: "vault", entry: record });
  expect(input("TOTP пользователя").value).toBe(firstTotp);
  expect(input("Значение поля 1").value).toBe(secondTotp);
  expect(input("Значение поля 1").type).toBe("password");
  click("Сохранить");
  expect(onSubmit).not.toHaveBeenCalled();
  expect(dialog().getByText(/дублирующее поле/)).toBeTruthy();
  for (const reserved of ["otp", "OTP", "TOTP", "totp", "Password", "TOTP Seed", "TOTP Settings"]) {
    change("Название поля 1", reserved);
    click("Сохранить");
    expect(onSubmit).not.toHaveBeenCalled();
    expect(dialog().getByText(/имена источников TOTP зарезервированы/)).toBeTruthy();
  }
  change("Название поля 1", "Bank");
  click("Сохранить");
  expect(onSubmit).not.toHaveBeenCalled();
  expect(dialog().getByText(/совпадает с полем типизированной записи/)).toBeTruthy();
  change("Название поля 1", "Резервный секрет");
  click("Сохранить");
  const saved = onSubmit.mock.calls[0][0];
  expect(saved.customFields).toContainEqual(field("Access.1.Totp", firstTotp, true));
  expect(saved.customFields).toContainEqual({ key: "Резервный секрет", value: secondTotp, protected: true });
  expect(saved.customFields).toContainEqual({ key: "Bank", value: "Bank name", protected: false });
});

test("legacy non-secret TOTP custom fields are preserved until they would become a TOTP source", () => {
  const legacyTotp = { key: "TOTP", value: "Ask admins.", protected: false };
  const record = { ...entry, customFields: [...entry.customFields, legacyTotp] };
  const { onSubmit } = openEditor({ mode: "edit", vaultId: "vault", entry: record });
  change("Значение поля 1", firstTotp);
  click("Сохранить");
  expect(onSubmit).not.toHaveBeenCalled();
  expect(dialog().getByText(/имена источников TOTP зарезервированы/)).toBeTruthy();
  change("Значение поля 1", legacyTotp.value);
  click("Сохранить");
  expect(onSubmit.mock.calls[0][0].customFields).toContainEqual(legacyTotp);
});

test("unknown access fields are kept and a renumbered access cannot acquire an opaque field silently", () => {
  const opaque = field("Access.4.Custom", "unknown secret", true);
  const record = {
    ...entry,
    customFields: [
      ...entry.customFields,
      field("Access.4.Username", "third"),
      field("Access.4.Password", "pass"),
      opaque,
    ],
  };
  const { onSubmit } = openEditor({ mode: "edit", vaultId: "vault", entry: record });
  click("Сохранить");
  expect(onSubmit).not.toHaveBeenCalled();
  expect(dialog().getByText(/номеру доступа, который изменится/)).toBeTruthy();
  fireEvent.click(dialog().getByRole("radio", { name: /^Логин/ }));
  click("Сменить тип");
  click("Сохранить");
  const saved = onSubmit.mock.calls[0][0];
  expect(saved.kind).toBe("login");
  expect(saved.customFields).toContainEqual(opaque);
});
