import { t } from "../i18n";
import { useDisclosure } from "../hooks/useDisclosure";
import {
  Fragment,
  useLayoutEffect,
  type RefObject,
  useEffect,
  useRef,
  useState,
  type ChangeEvent,
  type FormEvent,
  type ReactNode,
} from "react";
import { Eye, EyeOff, Plus, RefreshCw, Trash2 } from "lucide-react";

import { api } from "../lib/api";
import { kindIcon } from "./EntrySymbol";
import { DeviceEditor } from "./DeviceEditor";
import { WalletAddresses } from "./WalletAddresses";
import {
  accountError,
  accessTotpId,
  addressesError,
  deviceFields,
  hostError,
  isDeviceField,
  isDeviceSecret,
  isPrimaryCredentialField,
  readDevice,
  totpError,
  type Device,
} from "../lib/device";
import { cn } from "../lib/cn";
import { errorMessage } from "../lib/errors";
import { urlAliasesError } from "../lib/urlAliases";
import {
  ENTRY_KINDS,
  TYPED_FIELDS,
  fieldsForKind,
  isEntryKind,
  isTypedFieldKey,
  normalizeTypedValue,
  validateTypedValue,
  type EntryKind,
  type TypedField,
} from "../lib/entryTypes";
import {
  SEED_PHRASE_KEY,
  type CustomFieldInput,
  type EntryDetail,
  type EntryInput,
  type GroupDto,
  type PasswordOptions,
} from "../lib/types";
import { Button } from "./ui/Button";
import { Dialog } from "./ui/Dialog";
import { Field, Input, Textarea } from "./ui/Input";

export type EditorState =
  | { mode: "create"; vaultId: string; groupId: string; initialUrl?: string }
  | { mode: "edit"; vaultId: string; entry: EntryDetail; accessId?: string };

export interface EditorDraft {
  state: EditorState;
  title: string;
  username: string;
  password: string;
  url: string;
  urlAliases?: string[];
  notes: string;
  totp: string;
  tagsText: string;
  /** undefined означает, что исходный срок не редактировали; пустая строка снимает срок. */
  expiryDate?: string;
  kind: EntryKind;
  typedValues: Record<string, string>;
  device: Device;
  activeAccount: string;
  customFields: CustomFieldInput[];
  groupId: string;
}

interface EntryEditorProps {
  draftRef: RefObject<EditorDraft | null>;
  restored: EditorDraft | null;
  state: EditorState | null;
  groups: GroupDto | null;
  autoSave: boolean;
  canSave: boolean;
  closing?: boolean;
  onDraftChange?: (draft: EditorDraft) => void;
  onClose: () => void;
  /** Возвращает текст ошибки или null при успехе. */
  onSubmit: (input: EntryInput, groupId: string) => Promise<string | null>;
}

const DEFAULT_GENERATOR: PasswordOptions = {
  length: 20,
  uppercase: true,
  lowercase: true,
  digits: true,
  symbols: true,
  excludeAmbiguous: true,
};

// Стандартные ключи KeePass и источники TOTP Rust-бэкенд обрабатывает отдельно от customFields.
const RESERVED_CUSTOM_FIELDS = new Set([
  "Title",
  "UserName",
  "Password",
  "URL",
  "Notes",
  "otp",
  "OTP",
  "TOTP Seed",
  "TOTP Settings",
]);

function isReservedCustomField(field: CustomFieldInput) {
  const key = field.key.trim();
  if (RESERVED_CUSTOM_FIELDS.has(key)) return true;
  if (key !== "TOTP" && key !== "totp") return false;
  // В старых базах эти имена могут принадлежать обычным текстовым полям.
  const value = field.value.trim();
  return value.toLowerCase().startsWith("otpauth://") || /^[A-Za-z2-7]{16,}$/.test(value.replace(/[\s-]/g, ""));
}

interface GroupOption {
  id: string;
  label: string;
}

function flatten(group: GroupDto, keepId?: string, depth = 0, inBin = false, out: GroupOption[] = []): GroupOption[] {
  const deleted = inBin || group.isRecycleBin;
  if (!deleted || group.id === keepId)
    out.push({ id: group.id, label: depth === 0 ? t("Корень базы") : `${"\u00A0\u00A0".repeat(depth)}${group.name}` });
  for (const child of group.children) flatten(child, keepId, depth + 1, deleted, out);
  return out;
}

function localDate(date: Date): string {
  if (Number.isNaN(date.getTime())) return "";
  const year = String(date.getFullYear()).padStart(4, "0");
  const month = String(date.getMonth() + 1).padStart(2, "0");
  const day = String(date.getDate()).padStart(2, "0");
  return `${year}-${month}-${day}`;
}

function expiryDateFor(state: EditorState): string {
  const expiresAt = state.mode === "edit" ? state.entry.expiresAt : null;
  return expiresAt == null ? "" : localDate(new Date(expiresAt * 1000));
}

function initialDraft(state: EditorState): EditorDraft {
  const entry = state.mode === "edit" ? state.entry : null;
  const entryKind = entry?.kind;
  const kind = isEntryKind(entryKind) ? entryKind : "login";
  const device =
    kind === "server" && entry
      ? readDevice(entry.username, entry.password, entry.customFields)
      : readDevice("", "", []);
  const typedValues: Record<string, string> = {};
  const customFields: CustomFieldInput[] = [];
  for (const field of entry?.customFields ?? []) {
    if (kind === "server" && isDeviceField(field.key)) {
      const totpId = accessTotpId(field.key);
      // При совпадающих именах TOTP в разном регистре нельзя потерять второе значение.
      // Оно остаётся дополнительным защищённым полем, пока пользователь сам его не разрешит.
      if (!totpId || device.accounts.find((row) => row.id === totpId)?.totp.trim() === field.value.trim()) continue;
    }
    if (isTypedFieldKey(field.key)) typedValues[field.key] = field.value;
    else
      customFields.push({
        key: field.key,
        value: field.value,
        protected: field.protected || isDeviceSecret(field.key),
      });
  }
  const accessId = state.mode === "edit" ? state.accessId : undefined;
  return {
    state,
    title: entry?.title ?? "",
    username: entry?.username ?? "",
    password: entry?.password ?? "",
    url: state.mode === "create" ? state.initialUrl ?? "" : state.entry.url,
    urlAliases: entry?.urlAliases ?? [],
    notes: entry?.notes ?? "",
    totp: entry?.totp ?? "",
    tagsText: entry?.tags.join(", ") ?? "",
    kind,
    typedValues,
    customFields,
    groupId: state.mode === "create" ? state.groupId : state.entry.groupId,
    device,
    activeAccount: device.accounts.find((account) => account.id === accessId)?.id ?? device.accounts[0].id,
  };
}

// В сохранённом до обновления черновике этих полей может ещё не быть.
function completeDevice(device: Device, original?: Device): Device {
  return {
    ...device,
    addresses: device.addresses ?? [],
    protectedType: device.protectedType ?? original?.protectedType,
    accounts: device.accounts.map((account) => ({
      ...account,
      address: account.address ?? "",
      role: account.role ?? "",
      environment: account.environment ?? "",
      totp: account.totp ?? "",
      rotateAt: account.rotateAt ?? "",
      protectedFields:
        account.protectedFields ?? original?.accounts.find((row) => row.id === account.id)?.protectedFields,
    })),
  };
}

/** Смена вкладки пользователя или видимости секрета сама по себе не меняет запись. */
export function draftChanged(draft: EditorDraft | null): boolean {
  if (!draft) return false;
  const comparable = ({
    state: _state,
    activeAccount: _activeAccount,
    expiryDate,
    urlAliases,
    device,
    typedValues,
    ...fields
  }: EditorDraft) => ({
    ...fields,
    expiryDate,
    urlAliases: urlAliases ?? [],
    typedValues: Object.fromEntries(
      Object.entries(typedValues)
        .filter(([, value]) => value)
        .sort(([a], [b]) => a.localeCompare(b)),
    ),
    device:
      fields.kind === "server"
        ? {
            type: device.type,
            addresses: device.addresses ?? [],
            accounts: completeDevice(device).accounts.map(
              ({ id: _id, keyError: _keyError, protectedFields: _protectedFields, ...account }) => account,
            ),
          }
        : undefined,
  });
  return JSON.stringify(comparable(draft)) !== JSON.stringify(comparable(initialDraft(draft.state)));
}

export function EntryEditor({
  state,
  groups,
  onClose,
  onSubmit,
  restored,
  draftRef,
  autoSave,
  canSave,
  closing = false,
  onDraftChange,
}: EntryEditorProps) {
  const [loadedState, setLoadedState] = useState<EditorState | null>(null);
  const [title, setTitle] = useState("");
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [url, setUrl] = useState("");
  const [urlAliases, setUrlAliases] = useState<string[]>([]);
  const [notes, setNotes] = useState("");
  const [totp, setTotp] = useState("");
  const [tagsText, setTagsText] = useState("");
  const [expiryDate, setExpiryDate] = useState<string>();
  const [kind, setKind] = useState<EntryKind>("login");
  const [device, setDevice] = useState<Device>(() => readDevice("", "", []));
  const [activeAccount, setActiveAccount] = useState("1");
  const [reading, setReading] = useState(false);
  const [switchTo, setSwitchTo] = useState<EntryKind | null>(null);
  const [typedValues, setTypedValues] = useState<Record<string, string>>({});
  const [customFields, setCustomFields] = useState<CustomFieldInput[]>([]);
  const [groupId, setGroupId] = useState("");
  const [showSecrets, setShowSecrets] = useDisclosure();
  const [revealed, setRevealed] = useDisclosure();
  const [confirmTotp, setConfirmTotp] = useState(false);
  const [confirmSeed, setConfirmSeed] = useState(false);
  const [generatorOpen, setGeneratorOpen] = useState(false);
  const [generator, setGenerator] = useState<PasswordOptions>(DEFAULT_GENERATOR);
  const [errors, setErrors] = useState<Record<string, string>>({});
  const [busy, setBusy] = useState(false);
  const submitting = useRef(false);
  const [discardPrompt, setDiscardPrompt] = useState(false);
  const titleRef = useRef<HTMLInputElement>(null);
  const expiryRef = useRef<HTMLInputElement>(null);
  const newAliasIndex = useRef<number | null>(null);

  useEffect(() => {
    if (!state) return;
    setErrors({});
    setShowSecrets(false);
    setRevealed(false);
    setSwitchTo(null);
    setConfirmTotp(false);
    setConfirmSeed(false);
    setGeneratorOpen(false);
    setGenerator(DEFAULT_GENERATOR);

    const initial = restored ?? initialDraft(state);
    setTitle(initial.title);
    setUsername(initial.username);
    setPassword(initial.password);
    setUrl(initial.url);
    setUrlAliases(initial.urlAliases ?? (state.mode === "edit" ? state.entry.urlAliases ?? [] : []));
    setNotes(initial.notes);
    setTotp(initial.totp);
    setTagsText(initial.tagsText);
    setExpiryDate(initial.expiryDate);
    setDevice(completeDevice(initial.device, restored ? initialDraft(state).device : undefined));
    setActiveAccount(initial.activeAccount);
    setTypedValues(initial.typedValues);
    setCustomFields(initial.customFields);
    setKind(initial.kind);
    setGroupId(initial.groupId);
    setDiscardPrompt(false);
    setLoadedState(state);
  }, [state, restored]);

  useLayoutEffect(() => {
    if (!state || loadedState !== state) return;
    const draft: EditorDraft = {
      state, title, username, password, url, urlAliases, notes, totp, tagsText, expiryDate,
      kind, typedValues, customFields, groupId, device, activeAccount,
    };
    draftRef.current = draft;
    onDraftChange?.(draft);
    return () => {
      draftRef.current = null;
    };
  }, [
    state, loadedState, title, username, password, url, urlAliases, notes, totp, tagsText, expiryDate,
    kind, typedValues, customFields, groupId, device, activeAccount, draftRef, onDraftChange,
  ]);

  if (!state) return null;

  const options = groups ? flatten(groups, state.mode === "edit" ? state.entry.groupId : undefined) : [];
  const isEdit = state.mode === "edit";
  const originalExpiryDate = expiryDateFor(state);
  const changeExpiryDate = (date: string) => setExpiryDate(date === originalExpiryDate ? undefined : date);
  const typedFieldsForKind = fieldsForKind(kind);
  const hasSavedAliases = state.mode === "edit" && Boolean(state.entry.urlAliases?.length);
  const seedWords = (typedValues[SEED_PHRASE_KEY] ?? "").split(/\s+/).filter(Boolean).length;
  const requestClose = () => {
    if (submitting.current || reading || closing) return;
    if (discardPrompt) setDiscardPrompt(false);
    else if (draftChanged(draftRef.current)) setDiscardPrompt(true);
    else onClose();
  };

  const changeKind = (target: EntryKind) => {
    setSwitchTo(null);
    setShowSecrets(false);
    setRevealed(false);
    setErrors({});
    if (kind === "server") {
      setUsername(device.accounts[0].username);
      setPassword(device.accounts[0].password);
    }
    if (target === "server") {
      setDevice(readDevice(username, password, []));
      setActiveAccount("1");
    }
    setKind(target);
  };

  const setTypedValue = (key: string, value: string) => {
    if (key === SEED_PHRASE_KEY) setConfirmSeed(false);
    setTypedValues((current) => ({ ...current, [key]: value }));
  };

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (submitting.current || reading || switchTo) return;
    setDiscardPrompt(false);

    const nextErrors: Record<string, string> = {};
    // Сохраняем исходное время KeePass, если пользователь не изменил дату.
    let expiresAt: number | null | undefined;
    if (expiryRef.current?.validity.badInput) {
      nextErrors.expiry = t("Укажите допустимую дату");
    } else if (expiryDate !== undefined) {
      if (!expiryDate) expiresAt = null;
      else {
        const nextDay = new Date(`${expiryDate}T00:00:00`);
        if (!/^(?!0000)\d{4}-\d{2}-\d{2}$/.test(expiryDate) || localDate(nextDay) !== expiryDate) {
          nextErrors.expiry = t("Укажите допустимую дату");
        } else {
          // Местные сутки могут иметь разную длительность при переводе часов.
          nextDay.setDate(nextDay.getDate() + 1);
          nextDay.setHours(0, 0, 0, 0);
          expiresAt = Math.floor(nextDay.getTime() / 1000) - 1;
        }
      }
    }
    const previousSeed =
      state.mode === "edit" && state.entry.customFields.find((f) => f.key === SEED_PHRASE_KEY)?.value;
    if (previousSeed && previousSeed !== typedValues[SEED_PHRASE_KEY] && !confirmSeed) {
      setConfirmSeed(true);
      setErrors({
        form: t("Старая seed-фраза будет заменена. Проверьте резервную копию и нажмите «Сохранить» ещё раз для подтверждения."),
      });
      return;
    }
    if (!title.trim()) nextErrors.title = t("Укажите название записи");
    if (!options.some((option) => option.id === groupId)) nextErrors.form = t("Выберите группу вне корзины");
    const customKeys = customFields.map((field) => field.key.trim()).filter(Boolean);
    if (new Set(customKeys).size !== customKeys.length)
      nextErrors.form = t("Названия дополнительных полей должны различаться");
    if (customFields.some((field) => !field.key.trim() && field.value))
      nextErrors.form = t("Укажите название дополнительного поля или удалите поле явно");
    if (customFields.some(isReservedCustomField))
      nextErrors.form =
        t("Стандартные имена KeePass и имена источников TOTP зарезервированы. Выберите другое название дополнительного поля.");

    if (kind === "login") {
      const problem = urlAliasesError(url, urlAliases);
      if (problem) nextErrors["entry-url-alias-" + problem.index] = errorMessage(problem.message);
    }
    if (kind === "server") {
      const invalidHost = hostError(url);
      if (invalidHost) nextErrors.host = invalidHost;
      const invalidAddresses = addressesError(url, device.addresses);
      if (invalidAddresses) nextErrors.addresses = invalidAddresses;
      const invalid = device.accounts.find((account) => accountError(account, device.addresses));
      if (invalid) {
        setActiveAccount(invalid.id);
        nextErrors.access = accountError(invalid, device.addresses)!;
      }
      if (customFields.some((f) => accessTotpId(f.key.trim())))
        nextErrors.form =
          t("Обнаружено дополнительное поле TOTP доступа. Уточните секрет пользователя и переименуйте или удалите дублирующее поле.");
      else if (customFields.some((f) => isDeviceField(f.key.trim())))
        nextErrors.form =
          t("Имена Passmanager.Access, Passmanager.Address и Passmanager.DeviceType зарезервированы для устройства. Переименуйте дополнительное поле.");
      if (state.mode === "edit" && state.entry.kind === "server") {
        const previous = readDevice(state.entry.username, state.entry.password, state.entry.customFields);
        const orphaned = customFields.some((field) => {
          const key = field.key.trim();
          const id = /^Passmanager\.Access\.([1-9]\d*)\./i.exec(key)?.[1];
          if (!id || isDeviceField(key) || isPrimaryCredentialField(key)) return false;
          if (!state.entry.customFields.some((original) => original.key === key)) return false;
          const currentOwner = device.accounts.find((_, index) => String(index + 1) === id);
          const originalOwner = previous.accounts.find((account) => account.id === id);
          return originalOwner ? currentOwner?.id !== id : Boolean(currentOwner);
        });
        if (orphaned)
          nextErrors.form =
            t("Дополнительное поле привязано к номеру доступа, который изменится. Переименуйте поле, чтобы сохранить его значение, или удалите его явно.");
      }
      if (device.accounts[0].id !== "1" && device.accounts[0].protectedFields?.includes("Username"))
        nextErrors.form = t("Защищённый логин нельзя сохранять как основной логин устройства");
    }
    const trimmedTotp = totp.trim();
    const invalidTotp = totpError(trimmedTotp);
    if (invalidTotp) nextErrors.totp = invalidTotp;

    // Проверяем поля выбранного типа; поля остальных типов сохраняем как есть.
    const currentKeys = new Set(typedFieldsForKind.map((field) => field.key));
    const typedFields: CustomFieldInput[] = [];
    for (const field of TYPED_FIELDS) {
      const original = state.mode === "edit" ? state.entry.customFields.find((f) => f.key === field.key) : undefined;
      const raw = typedValues[field.key] ?? "";
      if (original && original.value === raw) {
        typedFields.push(original);
        continue;
      }
      const value = normalizeTypedValue(field, raw);
      if (!value) continue;
      if (currentKeys.has(field.key)) {
        const problem = validateTypedValue(field, value);
        if (problem) nextErrors[field.key] = problem;
      }
      typedFields.push({ key: field.key, value, protected: Boolean(original?.protected || field.protected) });
    }
    if (typedFields.some((field) => customKeys.includes(field.key)))
      nextErrors.form =
        t("Название дополнительного поля совпадает с полем типизированной записи. Выберите другое название.");

    if (Object.keys(nextErrors).length > 0) {
      setErrors(nextErrors);
      const invalidAlias = Object.keys(nextErrors).find((key) => key.startsWith("entry-url-alias-"));
      if (nextErrors.title) titleRef.current?.focus();
      else if (nextErrors.expiry) expiryRef.current?.focus();
      else if (invalidAlias) document.getElementById(invalidAlias)?.focus();
      else if (nextErrors.host || nextErrors.addresses || nextErrors.access || nextErrors.form) {
        const panel = event.currentTarget;
        requestAnimationFrame(() => panel.querySelector('[role="alert"]')?.scrollIntoView?.({ block: "nearest" }));
      }
      return;
    }

    submitting.current = true;
    setBusy(true);
    setErrors({});
    try {
      const message = await onSubmit(
        {
          title: title.trim(),
          username: kind === "server" ? device.accounts[0].username : username,
          password: kind === "server" ? device.accounts[0].password : password,
          url: kind === "server" ? url.trim() : url,
          ...(hasSavedAliases || (kind === "login" && urlAliases.length)
            ? { urlAliases: kind === "login" ? urlAliases.map((alias) => alias.trim()) : [] }
            : {}),
          notes,
          ...(expiresAt !== undefined ? { expiresAt } : {}),
          totp: trimmedTotp || null,
          kind,
          tags: tagsText
            .split(",")
            .map((tag) => tag.trim())
            .filter(Boolean),
          customFields: [
            ...customFields.map((field) => ({
              ...field,
              protected: field.protected || isDeviceSecret(field.key.trim()),
            })),
            ...typedFields,
            ...(kind === "server" ? deviceFields(device) : []),
          ],
        },
        groupId,
      );
      if (message) setErrors({ form: message });
    } catch (cause) {
      setErrors({ form: errorMessage(cause) });
    } finally {
      submitting.current = false;
      setBusy(false);
    }
  };

  const generatePassword = async () => {
    try {
      setPassword(await api.generatePassword(generator));
      setRevealed(!document.hidden && document.hasFocus());
    } catch (cause) {
      setErrors({ form: errorMessage(cause) });
    }
  };

  const generateSecret = async () => {
    if (totp && !confirmTotp) {
      setConfirmTotp(true);
      return;
    }
    setConfirmTotp(false);
    try {
      setTotp(await api.generateTotpSecret());
      setErrors((current) => {
        const next = { ...current };
        delete next.totp;
        return next;
      });
    } catch (cause) {
      setErrors({ form: errorMessage(cause) });
    }
  };

  const updateField = (index: number, patch: Partial<CustomFieldInput>) => {
    setCustomFields((current) => current.map((field, i) => (i === index ? { ...field, ...patch } : field)));
  };

  const seedHint = (
    <span className="flex flex-wrap items-center gap-x-2">
      <span>
        {seedWords > 0 ? t("Слов: {0}.", seedWords) : t("Слова через пробел.")} {t("Поле всегда защищено и не участвует в поиске.")}
      </span>
    </span>
  );

  return (
    <Dialog
      open
      onClose={requestClose}
      busy={busy || reading || closing}
      size="lg"
      title={isEdit ? t("Изменить запись") : t("Новая запись")}
      description={
        discardPrompt
          ? t("В форме есть несохранённые изменения. Сохраните запись, продолжите редактирование или отбросьте правки.")
          : autoSave && canSave
            ? t("Изменения будут сохранены в файл базы.")
            : t("Изменения будут применены в памяти. Сохраните базу на диск отдельно.")
      }
      footer={
        <>
          {discardPrompt ? (
            <>
              <Button variant="ghost" disabled={closing} onClick={() => setDiscardPrompt(false)}>
                {t("Продолжить редактирование")}
              </Button>
              <Button variant="destructive" disabled={closing} onClick={onClose}>
                {t("Отбросить")}
              </Button>
            </>
          ) : (
            <Button variant="ghost" onClick={requestClose} disabled={busy || closing}>
              {t("Отмена")}
            </Button>
          )}
          <Button
            type="submit"
            form="entry-form"
            variant="primary"
            disabled={busy || reading || closing || Boolean(switchTo)}
            aria-busy={busy || reading || closing}
          >
            {busy ? t("Сохраняем…") : isEdit ? (autoSave && canSave ? t("Сохранить") : t("Применить")) : t("Создать")}
          </Button>
        </>
      }
    >
      <form id="entry-form" onSubmit={(event) => void submit(event)} className="space-y-4" noValidate inert={busy || closing}>
        {errors.form ? (
          <p role="alert" className="rounded-md bg-destructive/10 px-3 py-2 text-xs text-destructive">
            {errors.form}
          </p>
        ) : null}

        <Field label={t("Название")} htmlFor="entry-title" error={errors.title}>
          <Input
            id="entry-title"
            ref={titleRef}
            value={title}
            onChange={(event) => setTitle(event.target.value)}
            data-autofocus
            spellCheck={false}
            aria-invalid={errors.title ? "true" : undefined}
            aria-describedby={errors.title ? "entry-title-error" : undefined}
            placeholder={kind === "server" ? t("Например, роутер офиса") : t("Например, GitHub")}
          />
        </Field>

        <fieldset>
          <legend className="mb-1.5 block text-xs font-medium text-muted-foreground">{t("Тип записи")}</legend>
          <div className="grid grid-cols-2 gap-2 sm:grid-cols-3">
            {ENTRY_KINDS.map((definition) => {
              const Icon = kindIcon[definition.id];
              return (
                <label
                  key={definition.id}
                  className={cn(
                    "cursor-pointer rounded-md border px-2.5 py-2 transition-colors duration-100",
                    "focus-within:ring-2 focus-within:ring-ring focus-within:ring-offset-2 focus-within:ring-offset-background",
                    kind === definition.id ? "border-primary bg-accent text-accent-foreground" : "border-border hover:bg-accent/60",
                  )}
                >
                  <input
                    type="radio"
                    disabled={reading || busy}
                    name="entry-kind"
                    value={definition.id}
                    checked={kind === definition.id}
                    onChange={() => {
                      if (
                        kind === "server" &&
                        (device.accounts.length > 1 ||
                          device.addresses.length > 0 ||
                          device.accounts[0].privateKey ||
                          device.accounts[0].passphrase ||
                          device.accounts[0].address ||
                          device.accounts[0].role ||
                          device.accounts[0].environment ||
                          device.accounts[0].totp ||
                          device.accounts[0].rotateAt ||
                          device.accounts[0].protocol !== "SSH" ||
                          device.accounts[0].port !== "22" ||
                          device.protectedType ||
                          device.accounts[0].protectedFields?.length ||
                          device.type !== "Сервер")
                      ) {
                        setSwitchTo(definition.id);
                      } else changeKind(definition.id);
                    }}
                    className="sr-only"
                  />
                  <span className="flex items-center gap-2 text-sm font-semibold">
                    <Icon size={16} aria-hidden className="shrink-0 text-primary" />
                    {definition.label}
                  </span>
                  <span className="mt-1 block text-xs leading-snug text-muted-foreground">
                    {definition.description}
                  </span>
                </label>
              );
            })}
          </div>
        </fieldset>

        {switchTo && (
          <div role="alert" className="space-y-2 rounded-md border border-warning bg-warning/10 p-3 text-xs">
            <p>
              {t("При смене типа сохранятся логин и пароль первого пользователя. Остальные доступы, дополнительные адреса, ключи, настройки подключения, TOTP пользователей и сроки ротации будут удалены.")}
            </p>
            <div className="flex gap-2">
              <Button size="sm" onClick={() => setSwitchTo(null)}>
                {t("Отмена смены типа")}
              </Button>
              <Button size="sm" variant="destructive" onClick={() => changeKind(switchTo)}>
                {t("Сменить тип")}
              </Button>
            </div>
          </div>
        )}
        {kind === "server" && (
          <fieldset className="min-w-0" disabled={busy || reading || Boolean(switchTo)}>
            <DeviceEditor
              key={`${state.vaultId}:${state.mode === "edit" ? state.entry.id : state.groupId}`}
              device={device}
              setDevice={setDevice}
              host={url}
              setHost={setUrl}
              active={activeAccount}
              setActive={setActiveAccount}
              validate={Boolean(errors.access)}
              hostError={errors.host}
              addressesError={errors.addresses}
              onReading={setReading}
            />
          </fieldset>
        )}
        {kind === "login" ? (
          <>
            <div className="grid gap-4 sm:grid-cols-2">
              <Field label={t("Логин")} htmlFor="entry-username">
                <Input
                  id="entry-username"
                  value={username}
                  onChange={(event) => setUsername(event.target.value)}
                  autoComplete="off"
                  spellCheck={false}
                  placeholder="octocat"
                />
              </Field>
              <Field label={t("Сайт")} htmlFor="entry-url">
                <Input
                  id="entry-url"
                  type="url"
                  inputMode="url"
                  value={url}
                  onChange={(event) => setUrl(event.target.value)}
                  autoComplete="off"
                  spellCheck={false}
                  placeholder="https://github.com"
                />
              </Field>
            </div>

            <div className="space-y-2">
              {urlAliases.map((alias, index) => {
                const id = "entry-url-alias-" + index;
                return (
                  <Field key={id} label={t("Дополнительный сайт {0}", index + 1)} htmlFor={id} error={errors[id]}>
                    <div className="flex items-center gap-2">
                      <Input
                        id={id}
                        ref={(input) => {
                          if (input && newAliasIndex.current === index) {
                            newAliasIndex.current = null;
                            input.focus();
                          }
                        }}
                        type="url"
                        inputMode="url"
                        value={alias}
                        onChange={(event) => {
                          const value = event.target.value;
                          setUrlAliases((current) => current.map((item, row) => row === index ? value : item));
                        }}
                        autoComplete="off"
                        spellCheck={false}
                        placeholder="https://login.example.com"
                        aria-invalid={Boolean(errors[id])}
                        aria-describedby={errors[id] ? id + "-error" : undefined}
                      />
                      <Button
                        variant="ghost"
                        size="icon"
                        onClick={() => {
                          setUrlAliases((current) => current.filter((_, row) => row !== index));
                          setErrors((current) => Object.fromEntries(
                            Object.entries(current).filter(([key]) => !key.startsWith("entry-url-alias-")),
                          ));
                        }}
                        aria-label={t("Удалить дополнительный сайт {0}", index + 1)}
                      >
                        <Trash2 size={16} aria-hidden />
                      </Button>
                    </div>
                  </Field>
                );
              })}
              {urlAliases.length > 0 && (
                <p className="text-xs text-muted-foreground">
                  {t("Расширение сопоставляет точный HTTPS-хост и порт каждого сайта.")}
                </p>
              )}
              <Button
                variant="ghost"
                size="sm"
                onClick={() => {
                  newAliasIndex.current = urlAliases.length;
                  setUrlAliases((current) => [...current, ""]);
                }}
              >
                <Plus size={14} aria-hidden />
                {t("Добавить сайт")}
              </Button>
            </div>

            <Field
              label={t("Пароль")}
              htmlFor="entry-password"
              hint={
                <button
                  type="button"
                  onClick={() => setGeneratorOpen((current) => !current)}
                  className="text-primary underline-offset-2 hover:underline focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
                >
                  {generatorOpen ? t("Скрыть генератор") : t("Сгенерировать пароль")}
                </button>
              }
            >
              <div className="relative">
                <Input
                  id="entry-password"
                  type={revealed ? "text" : "password"}
                  value={password}
                  onChange={(event) => setPassword(event.target.value)}
                  autoComplete="new-password"
                  spellCheck={false}
                  className="pr-10 font-mono"
                />
                <button
                  type="button"
                  onClick={() => setRevealed((current) => !current)}
                  aria-label={revealed ? t("Скрыть пароль") : t("Показать пароль")}
                  className="absolute top-1/2 right-1.5 -translate-y-1/2 rounded-sm p-1.5 text-muted-foreground transition-colors duration-100 hover:bg-accent hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
                >
                  {revealed ? (
                    <EyeOff className="h-4 w-4" aria-hidden="true" />
                  ) : (
                    <Eye className="h-4 w-4" aria-hidden="true" />
                  )}
                </button>
              </div>
            </Field>

            {generatorOpen ? (
              <div className="space-y-3 rounded-md border border-border bg-muted/40 p-3">
                <div className="flex items-center justify-between gap-3">
                  <label htmlFor="generator-length" className="text-xs font-medium">
                    {t("Длина:")} <span className="font-mono tabular-nums">{generator.length}</span>
                  </label>
                  <input
                    id="generator-length"
                    type="range"
                    min={8}
                    max={64}
                    value={generator.length}
                    onChange={(event) => setGenerator({ ...generator, length: Number(event.target.value) })}
                    className="h-2 w-48 accent-primary"
                  />
                </div>
                <fieldset className="flex flex-wrap gap-x-4 gap-y-2">
                  <legend className="sr-only">{t("Наборы символов")}</legend>
                  {(
                    [
                      ["uppercase", "A–Z"],
                      ["lowercase", "a–z"],
                      ["digits", "0–9"],
                      ["symbols", t("Символы")],
                      ["excludeAmbiguous", t("Без похожих")],
                    ] as const
                  ).map(([key, label]) => (
                    <label key={key} className="flex items-center gap-1.5 text-xs">
                      <input
                        type="checkbox"
                        checked={generator[key]}
                        onChange={(event) => setGenerator({ ...generator, [key]: event.target.checked })}
                        className="h-4 w-4 rounded-sm accent-primary"
                      />
                      {label}
                    </label>
                  ))}
                </fieldset>
                <Button variant="secondary" size="sm" onClick={() => void generatePassword()}>
                  <RefreshCw className="h-3.5 w-3.5" aria-hidden="true" />
                  {t("Сгенерировать")}
                </Button>
              </div>
            ) : null}

            <Field
              label="TOTP"
              htmlFor="entry-totp"
              error={errors.totp}
              hint={t("otpauth://-ссылка или секрет Base32. Код появится в карточке записи.")}
            >
              <Input
                id="entry-totp"
                type={showSecrets ? "text" : "password"}
                autoComplete="off"
                value={totp}
                onChange={(event) => {
                  setConfirmTotp(false);
                  setTotp(event.target.value);
                }}
                spellCheck={false}
                className="font-mono"
                aria-invalid={errors.totp ? "true" : undefined}
                aria-describedby={errors.totp ? "entry-totp-error" : undefined}
                placeholder="JBSWY3DPEHPK3PXP"
              />
              <Button variant="ghost" size="sm" onClick={() => void generateSecret()}>
                {confirmTotp
                  ? t("Подтвердить замену секрета TOTP")
                  : totp
                    ? t("Заменить секрет TOTP")
                    : t("Сгенерировать секрет TOTP")}
              </Button>
            </Field>
          </>
        ) : null}

        {typedFieldsForKind.length > 0 ? (
          <div className="grid gap-4 sm:grid-cols-2">
            {typedFieldsForKind.map((field) => (
              <Fragment key={field.key}>
                <TypedFieldInput
                  field={field}
                  hidden={
                    !showSecrets &&
                    Boolean(
                      field.protected ||
                        (state.mode === "edit" && state.entry.customFields.find((f) => f.key === field.key)?.protected),
                    )
                  }
                  value={typedValues[field.key] ?? ""}
                  error={errors[field.key]}
                  hint={field.key === SEED_PHRASE_KEY ? seedHint : undefined}
                  onChange={(value) => setTypedValue(field.key, value)}
                  className={field.wide ? "sm:col-span-2" : undefined}
                />
                {field.key === SEED_PHRASE_KEY && <WalletAddresses phrase={typedValues[field.key] ?? ""} auto />}
              </Fragment>
            ))}
          </div>
        ) : null}

        {kind === "server" && (
          <Field label={t("TOTP устройства")} htmlFor="device-totp" error={errors.totp}>
            <Input
              id="device-totp"
              type="password"
              autoComplete="off"
              value={totp}
              onChange={(e) => setTotp(e.target.value)}
            />
          </Field>
        )}
        {kind !== "note" && kind !== "server" && (
          <Button size="sm" variant="ghost" onClick={() => setShowSecrets((shown) => !shown)}>
            {showSecrets
              ? t("Скрыть защищённые поля")
              : kind === "login"
                ? t("Показать секрет TOTP")
                : t("Показать защищённые поля")}
          </Button>
        )}
        <Field label={t("Заметки")} htmlFor="entry-notes">
          <Textarea id="entry-notes" value={notes} onChange={(event) => setNotes(event.target.value)} rows={4} />
        </Field>

        <Field
          label={t("Срок действия записи")}
          htmlFor="entry-expiry"
          error={errors.expiry}
          hint={t("Без даты срок не ограничен. При смене даты срок истекает в конце выбранного дня по местному времени.")}
        >
          <div className="flex items-center gap-2">
            <Input
              id="entry-expiry"
              ref={expiryRef}
              type="date"
              min="0001-01-01"
              max="9999-12-31"
              value={expiryDate ?? originalExpiryDate}
              onChange={(event) => {
                // Неполная дата может иметь пустое value. Сохраняем последнюю допустимую дату в черновике.
                if (!event.currentTarget.validity.badInput) changeExpiryDate(event.currentTarget.value);
              }}
              className="min-w-0 flex-1"
              aria-invalid={errors.expiry ? "true" : undefined}
              aria-describedby={errors.expiry ? "entry-expiry-error" : undefined}
            />
            <Button
              variant="ghost"
              size="sm"
              disabled={!(expiryDate ?? originalExpiryDate)}
              onClick={() => changeExpiryDate("")}
            >
              {t("Убрать срок")}
            </Button>
          </div>
        </Field>

        <div className="grid gap-4 sm:grid-cols-2">
          <Field label={t("Теги")} htmlFor="entry-tags" hint={t("Через запятую")}>
            <Input
              id="entry-tags"
              value={tagsText}
              onChange={(event) => setTagsText(event.target.value)}
              spellCheck={false}
              placeholder="dev, work"
            />
          </Field>
          <Field label={t("Группа")} htmlFor="entry-group">
            <select
              id="entry-group"
              value={groupId}
              onChange={(event) => setGroupId(event.target.value)}
              className="h-9 w-full rounded-md border border-input bg-background px-3 text-sm text-foreground transition-colors duration-100 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 focus-visible:ring-offset-background"
            >
              {options.map((option) => (
                <option key={option.id} value={option.id}>
                  {option.label}
                </option>
              ))}
            </select>
          </Field>
        </div>

        <fieldset className="space-y-2">
          <legend className="text-xs font-medium text-muted-foreground">{t("Дополнительные поля")}</legend>
          {customFields.length > 0 ? (
            // Сетка с фиксированными колонками: название, значение, признак скрытого поля.
            <div className="grid grid-cols-[minmax(0,1fr)_minmax(0,1.5fr)_auto_auto] items-center gap-x-2 gap-y-2">
              <span className="text-xs text-muted-foreground">{t("Название")}</span>
              <span className="text-xs text-muted-foreground">{t("Значение")}</span>
              <span className="text-xs text-muted-foreground">{t("Скрытое")}</span>
              <span aria-hidden="true" />
              {customFields.map((field, index) => (
                <Fragment key={index}>
                  <Input
                    value={field.key}
                    onChange={(event) => updateField(index, { key: event.target.value })}
                    aria-label={t("Название поля {0}", index + 1)}
                    placeholder={t("Например: Счёт")}
                    spellCheck={false}
                  />
                  <Input
                    value={field.value}
                    onChange={(event) => updateField(index, { value: event.target.value })}
                    type={field.protected || isDeviceSecret(field.key.trim()) ? "password" : "text"}
                    aria-label={t("Значение поля {0}", index + 1)}
                    placeholder={t("Значение")}
                    spellCheck={false}
                  />
                  <label className="flex items-center justify-center px-1">
                    <input
                      type="checkbox"
                      checked={field.protected || isDeviceSecret(field.key.trim())}
                      disabled={isDeviceSecret(field.key.trim())}
                      onChange={(event) => updateField(index, { protected: event.target.checked })}
                      aria-label={t("Скрытое поле {0}", index + 1)}
                      className="h-4 w-4 rounded-sm accent-primary"
                    />
                  </label>
                  <Button
                    variant="ghost"
                    size="icon"
                    onClick={() => setCustomFields((current) => current.filter((_, i) => i !== index))}
                    aria-label={t("Удалить поле {0}", index + 1)}
                  >
                    <Trash2 className="h-4 w-4 text-destructive" aria-hidden="true" />
                  </Button>
                </Fragment>
              ))}
            </div>
          ) : null}
          <Button
            variant="ghost"
            size="sm"
            onClick={() => setCustomFields((current) => [...current, { key: "", value: "", protected: false }])}
          >
            <Plus className="h-3.5 w-3.5" aria-hidden="true" />
            {t("Добавить поле")}
          </Button>
        </fieldset>
      </form>
    </Dialog>
  );
}

interface TypedFieldInputProps {
  hidden: boolean;
  field: TypedField;
  value: string;
  error?: string;
  hint?: ReactNode;
  onChange: (value: string) => void;
  className?: string;
}

/** Поле типизированной записи: обычное, числовое или многострочное. */
function TypedFieldInput({ field, hidden, value, error, hint, onChange, className }: TypedFieldInputProps) {
  const id = `entry-typed-${field.key.toLowerCase().replace(/[^a-z0-9]+/g, "-")}`;
  const numeric = field.format === "cardNumber" || field.format === "cvv" || field.format === "pin";

  const shared = {
    id,
    value,
    onChange: (event: ChangeEvent<HTMLInputElement | HTMLTextAreaElement>) => onChange(event.target.value),
    spellCheck: false,
    autoComplete: "off",
    placeholder: field.placeholder,
    "aria-invalid": error ? ("true" as const) : undefined,
    "aria-describedby": error ? `${id}-error` : undefined,
  };

  return (
    <Field label={field.label} htmlFor={id} error={error} hint={hint} className={className}>
      {field.multiline && !hidden ? (
        <Textarea {...shared} rows={3} className="font-mono" />
      ) : (
        <Input
          {...shared}
          type={hidden ? "password" : "text"}
          inputMode={numeric ? "numeric" : undefined}
          className={cn(field.format && field.format !== "text" && "font-mono")}
        />
      )}
    </Field>
  );
}
