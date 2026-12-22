import { useDisclosure } from "../hooks/useDisclosure";
import { useRef, useState, type Dispatch, type SetStateAction } from "react";
import { Check, Eye, EyeOff, FileKey, Plus, Trash2, Upload, UserRound } from "lucide-react";
import { cn } from "../lib/cn";
import {
  DEVICE_TYPES,
  KEY_LIMIT,
  PORTS,
  accountError,
  importError,
  newAccount,
  type Account,
  type Device,
} from "../lib/device";
import { Button } from "./ui/Button";
import { Field, Input } from "./ui/Input";

interface Props {
  device: Device;
  setDevice: Dispatch<SetStateAction<Device>>;
  host: string;
  setHost: (value: string) => void;
  active: string;
  setActive: (id: string) => void;
  validate: boolean;
  onReading: (reading: boolean) => void;
  hostError?: string;
  addressesError?: string;
}

const selectClass =
  "h-9 w-full rounded-md border border-input bg-background px-2 text-sm focus-visible:outline-2 focus-visible:outline-ring";

function ChoiceField({
  id,
  label,
  value,
  choices,
  secret,
  disabledOption,
  optionLabel = (choice) => choice,
  onChange,
}: {
  id: string;
  label: string;
  value: string;
  choices: string[];
  secret?: boolean;
  disabledOption?: (value: string) => boolean;
  optionLabel?: (value: string) => string;
  onChange: (value: string) => void;
}) {
  const [revealed, setRevealed] = useDisclosure();
  return (
    <Field label={label} htmlFor={id}>
      <div className={cn(secret && "flex gap-1")}>
        {secret && !revealed ? (
          <Input id={id} type="password" value={value} readOnly autoComplete="off" className="min-w-0" />
        ) : (
          <select
            id={id}
            className={cn(selectClass, "min-w-0")}
            value={value}
            onChange={(e) => onChange(e.target.value)}
          >
            {!choices.includes(value) && <option value={value}>{optionLabel(value)}</option>}
            {choices.map((choice) => (
              <option key={choice} value={choice} disabled={disabledOption?.(choice)}>
                {optionLabel(choice)}
              </option>
            ))}
          </select>
        )}
        {secret && (
          <Button
            variant="ghost"
            size="icon"
            aria-label={`${revealed ? "Скрыть" : "Показать"} ${label.toLowerCase()}`}
            onClick={() => setRevealed(!revealed)}
          >
            {revealed ? <EyeOff className="size-4" /> : <Eye className="size-4" />}
          </Button>
        )}
      </div>
    </Field>
  );
}

export function DeviceEditor({
  device,
  setDevice,
  host,
  setHost,
  active,
  setActive,
  validate,
  onReading,
  hostError,
  addressesError,
}: Props) {
  const { accounts, addresses } = device;
  const user = accounts.find((row) => row.id === active) ?? accounts[0];
  const protectedPromotion = accounts[0] === user && accounts[1]?.protectedFields?.includes("Username");
  const [removeId, setRemoveId] = useState<string | null>(null);
  const update = (patch: Partial<Account>) => {
    setDevice((old) => ({
      ...old,
      accounts: old.accounts.map((row) => (row.id === user.id ? { ...row, ...patch } : row)),
    }));
  };
  const select = (id: string) => {
    setRemoveId(null);
    setActive(id);
  };
  const add = () => {
    const next = newAccount();
    next.protocol = user.protocol;
    next.port = user.port;
    next.protectedFields = user.protectedFields?.filter((name) => name === "Protocol" || name === "Port");
    setDevice({ ...device, accounts: [...accounts, next] });
    select(next.id);
  };
  const remove = () => {
    if (protectedPromotion) return;
    const remaining = accounts.filter((a) => a.id !== user.id);
    if (!remaining.length) return;
    setDevice({ ...device, accounts: remaining });
    select(remaining[0].id);
  };
  const boundAddress = (address: string) => Boolean(address && accounts.some((row) => row.address === address));
  const updateAddress = (index: number, value: string) => {
    if (boundAddress(addresses[index])) return;
    setDevice((old) => ({
      ...old,
      addresses: old.addresses.map((address, i) => (index === i ? value : address)),
    }));
  };
  const removeAddress = (index: number) => {
    if (boundAddress(addresses[index])) return;
    setDevice((old) => ({
      ...old,
      addresses: old.addresses.filter((_, i) => index !== i),
      protectedAddresses: old.protectedAddresses?.filter((i) => i !== index).map((i) => (i > index ? i - 1 : i)),
    }));
  };
  const error = validate ? accountError(user, addresses) : undefined;
  return (
    <section className="space-y-3" aria-label="Доступ к устройству">
      <div className="grid gap-3 sm:grid-cols-[2fr_3fr]">
        <ChoiceField
          label="Устройство"
          id="device-type"
          choices={DEVICE_TYPES}
          secret={device.protectedType}
          value={device.type}
          onChange={(type) => setDevice({ ...device, type })}
        />
        <Field label="IP-адрес или имя хоста" htmlFor="device-host" error={hostError}>
          <Input
            id="device-host"
            value={host}
            onChange={(event) => setHost(event.target.value)}
            placeholder="192.168.1.1 или server.example.com"
            autoComplete="off"
            spellCheck={false}
            aria-invalid={Boolean(hostError)}
          />
        </Field>
      </div>
      <div className="space-y-2">
        <div className="flex items-center justify-between gap-2">
          <h3 className="text-sm font-medium">Дополнительные адреса</h3>
          <Button
            size="sm"
            variant="ghost"
            onClick={() => setDevice((old) => ({ ...old, addresses: [...old.addresses, ""] }))}
          >
            <Plus className="size-4" aria-hidden />
            Добавить адрес
          </Button>
        </div>
        {addresses.map((address, index) => {
          const bound = boundAddress(address);
          const isProtected = device.protectedAddresses?.includes(index);
          return (
            <div key={index} className="space-y-1">
              <div className="flex items-center gap-1">
                <Input
                  aria-label={`Дополнительный адрес ${index + 1}`}
                  value={address}
                  type={isProtected ? "password" : "text"}
                  onChange={(event) => updateAddress(index, event.target.value)}
                  readOnly={bound}
                  spellCheck={false}
                  autoComplete="off"
                  placeholder="IP-адрес или имя хоста"
                  aria-invalid={Boolean(addressesError)}
                />
                <Button
                  size="icon"
                  variant="ghost"
                  aria-label={`Удалить адрес ${index + 1}`}
                  disabled={bound}
                  onClick={() => removeAddress(index)}
                >
                  <Trash2 className="size-4 text-destructive" aria-hidden />
                </Button>
              </div>
              {bound && (
                <p className="text-xs text-muted-foreground">
                  Чтобы изменить или удалить адрес, сначала выберите другой адрес у связанных пользователей.
                </p>
              )}
            </div>
          );
        })}
        {addressesError && (
          <p role="alert" className="text-xs text-destructive">
            {addressesError}
          </p>
        )}
      </div>
      <div className="space-y-2">
        <div className="flex items-center justify-between">
          <h3 className="text-sm font-medium">
            Пользователи <span className="text-muted-foreground">· {accounts.length}</span>
          </h3>
          <Button size="sm" variant="ghost" onClick={add}>
            <Plus className="size-4" aria-hidden />
            Добавить пользователя
          </Button>
        </div>
        <div className="overflow-hidden rounded-lg border border-border">
          {accounts.length > 1 && (
            <div
              className="flex flex-wrap gap-1 border-b border-border bg-muted/40 p-1.5"
              role="group"
              aria-label="Выбор пользователя"
            >
              {accounts.map((row, i) => (
                <button
                  type="button"
                  key={row.id}
                  aria-pressed={user.id === row.id}
                  onClick={() => select(row.id)}
                  className={cn(
                    "flex min-w-0 max-w-full items-center gap-1.5 rounded px-2.5 py-1.5 text-xs font-medium focus-visible:outline-ring",
                    row.id === user.id
                      ? "bg-background text-primary shadow-sm"
                      : "text-muted-foreground hover:bg-accent",
                    validate && accountError(row, addresses) && "text-destructive",
                  )}
                >
                  <UserRound className="size-3.5 shrink-0" aria-hidden />
                  <span className="max-w-36 truncate">
                    {row.protectedFields?.includes("Username")
                      ? `Пользователь ${i + 1}`
                      : row.username || `Пользователь ${i + 1}`}
                  </span>
                  <span className="text-[11px] opacity-70">
                    {!row.protectedFields?.includes("Protocol") && row.protocol}
                    {!row.protectedFields?.includes("Port") && row.port && " · " + row.port}
                  </span>
                </button>
              ))}
            </div>
          )}
          <div className="space-y-3 p-3">
            <div className="grid grid-cols-[minmax(0,1fr)_8rem_5.5rem] gap-3">
              <Field label="Логин" htmlFor="device-user">
                <Input
                  id="device-user"
                  type={user.protectedFields?.includes("Username") ? "password" : "text"}
                  autoComplete="off"
                  spellCheck={false}
                  placeholder="admin"
                  value={user.username}
                  onChange={(e) => update({ username: e.target.value })}
                />
              </Field>
              <ChoiceField
                key={user.id}
                label="Протокол"
                id="device-protocol"
                value={user.protocol}
                choices={Object.keys(PORTS)}
                secret={user.protectedFields?.includes("Protocol")}
                disabledOption={(protocol) => Boolean(user.privateKey) && protocol !== "SSH"}
                onChange={(protocol) => update({ protocol, port: PORTS[protocol], keyError: undefined })}
              />
              <Field label="Порт" htmlFor="device-port">
                <Input
                  id="device-port"
                  type={user.protectedFields?.includes("Port") ? "password" : "text"}
                  inputMode="numeric"
                  autoComplete="off"
                  value={user.port}
                  onChange={(e) => update({ port: e.target.value })}
                />
              </Field>
            </div>
            <ChoiceField
              key={`${user.id}-address`}
              label="Адрес подключения"
              id="device-account-address"
              value={user.address}
              choices={["", ...new Set(addresses.filter((address) => address.trim()))]}
              secret={user.protectedFields?.includes("Address")}
              optionLabel={(address) => {
                if (!address) return "Основной адрес";
                const index = addresses.indexOf(address);
                if (index < 0) return `${address} (нет в списке)`;
                return device.protectedAddresses?.includes(index) ? `Защищённый адрес ${index + 1}` : address;
              }}
              onChange={(address) => update({ address })}
            />
            <div className="grid gap-3 sm:grid-cols-3">
              <Field label="Роль" htmlFor="device-account-role">
                <Input
                  id="device-account-role"
                  value={user.role}
                  type={user.protectedFields?.includes("Role") ? "password" : "text"}
                  onChange={(event) => update({ role: event.target.value })}
                  placeholder="Администратор"
                  autoComplete="off"
                />
              </Field>
              <Field label="Окружение" htmlFor="device-account-environment">
                <Input
                  id="device-account-environment"
                  value={user.environment}
                  type={user.protectedFields?.includes("Environment") ? "password" : "text"}
                  onChange={(event) => update({ environment: event.target.value })}
                  placeholder="Production"
                  autoComplete="off"
                />
              </Field>
              <Field label="Дата ротации" htmlFor="device-account-rotate-at">
                <Input
                  id="device-account-rotate-at"
                  value={user.rotateAt}
                  type={user.protectedFields?.includes("RotateAt") ? "password" : "date"}
                  onChange={(event) => update({ rotateAt: event.target.value })}
                  autoComplete="off"
                />
              </Field>
            </div>
            <Secrets key={user.id} user={user} update={update} onReading={onReading} />
            {error && error !== user.keyError && (
              <p role="alert" className="text-xs text-destructive">
                {error}
              </p>
            )}
            {accounts.length > 1 &&
              (protectedPromotion ? (
                <p className="text-xs text-muted-foreground">
                  Сначала удалите следующий доступ с защищённым логином. Основной логин доступен обычным клиентам
                  KeePass.
                </p>
              ) : removeId === user.id ? (
                <div className="flex items-center justify-between gap-2 text-xs">
                  <span className="min-w-0 break-all">
                    Удалить доступ {(!user.protectedFields?.includes("Username") && user.username) || "пользователя"}{" "}
                    вместе с его секретами?
                  </span>
                  <Button size="sm" variant="ghost" onClick={() => setRemoveId(null)}>
                    Оставить
                  </Button>
                  <Button size="sm" variant="destructive" onClick={remove}>
                    Удалить доступ
                  </Button>
                </div>
              ) : (
                <Button size="sm" variant="ghost" className="text-destructive" onClick={() => setRemoveId(user.id)}>
                  <Trash2 className="size-3.5" aria-hidden />
                  Удалить пользователя
                </Button>
              ))}
          </div>
        </div>
      </div>
    </section>
  );
}

function SecretInput({
  id,
  label,
  value,
  onChange,
  placeholder,
}: {
  id: string;
  label: string;
  value: string;
  onChange: (value: string) => void;
  placeholder: string;
}) {
  const [show, setShow] = useDisclosure();
  return (
    <Field label={label} htmlFor={id}>
      <div className="flex gap-1">
        <Input
          type={show ? "text" : "password"}
          className="font-mono"
          id={id}
          autoComplete="new-password"
          spellCheck={false}
          value={value}
          onChange={(e) => onChange(e.target.value)}
          placeholder={placeholder}
        />
        <Button
          variant="ghost"
          size="icon"
          aria-label={`${show ? "Скрыть" : "Показать"} ${label.toLowerCase()}`}
          onClick={() => setShow(!show)}
        >
          {show ? <EyeOff className="size-4" /> : <Eye className="size-4" />}
        </Button>
      </div>
    </Field>
  );
}

function Secrets({
  user,
  update,
  onReading,
}: {
  user: Account;
  update: (patch: Partial<Account>) => void;
  onReading: (value: boolean) => void;
}) {
  const [removing, setRemoving] = useState(false);
  const picker = useRef<HTMLInputElement>(null);
  const accept = (text: string) => {
    const problem = importError(text);
    update(problem ? { keyError: problem } : { privateKey: text, keyError: undefined });
  };
  const readFile = async (file: File) => {
    if (file.size > KEY_LIMIT) {
      update({ keyError: "Размер ключа превышает 128 КиБ" });
      return;
    }
    onReading(true);
    try {
      accept(await file.text());
    } catch {
      update({ keyError: "Не удалось прочитать файл ключа" });
    } finally {
      onReading(false);
    }
  };
  return (
    <>
      <SecretInput
        id="device-password"
        label="Пароль"
        value={user.password}
        onChange={(password) => update({ password })}
        placeholder={
          user.protocol === "SSH" && !user.protectedFields?.includes("Protocol")
            ? "Необязательно при входе по ключу"
            : "Пароль пользователя"
        }
      />
      {user.protocol === "SSH" && (
        <div className="space-y-2">
          {user.privateKey ? (
            <>
              <div className="flex flex-wrap items-center gap-2 text-xs">
                <Check className="size-4 text-success" aria-hidden />
                <span className="mr-auto font-medium">Приватный SSH-ключ добавлен</span>
                {removing ? (
                  <>
                    <Button size="sm" variant="ghost" onClick={() => setRemoving(false)}>
                      Оставить
                    </Button>
                    <Button
                      size="sm"
                      variant="destructive"
                      onClick={() => {
                        update({ privateKey: "", passphrase: "" });
                        setRemoving(false);
                      }}
                    >
                      Удалить ключ и фразу
                    </Button>
                  </>
                ) : (
                  <Button size="sm" variant="ghost" onClick={() => setRemoving(true)}>
                    Убрать ключ
                  </Button>
                )}
              </div>
              <SecretInput
                id="device-passphrase"
                label="Парольная фраза"
                value={user.passphrase}
                onChange={(passphrase) => update({ passphrase })}
                placeholder="Если ключ защищён паролем"
              />
            </>
          ) : (
            <Field
              label="Приватный SSH-ключ"
              htmlFor="device-key"
              error={user.keyError}
              hint="OpenSSH, PEM или PuTTY до 128 КиБ. Ключ хранится внутри базы."
            >
              <div className="flex items-center gap-2">
                <div className="relative min-w-0 flex-1">
                  <FileKey className="absolute top-2.5 left-3 size-4 text-muted-foreground" aria-hidden />
                  <Input
                    type="password"
                    id="device-key"
                    value=""
                    onChange={() => {}}
                    onPaste={(event) => {
                      event.preventDefault();
                      accept(event.clipboardData.getData("text/plain"));
                    }}
                    autoComplete="off"
                    className="pl-9"
                    placeholder="Вставьте ключ из буфера"
                  />
                </div>
                <input
                  type="file"
                  ref={picker}
                  className="hidden"
                  aria-label="Файл приватного ключа"
                  onChange={(e) => {
                    const file = e.target.files?.[0];
                    e.target.value = "";
                    if (file) void readFile(file);
                  }}
                />
                <Button size="sm" onClick={() => picker.current?.click()}>
                  <Upload className="size-3.5" aria-hidden />
                  Из файла
                </Button>
              </div>
            </Field>
          )}
          {user.keyError && (
            <Button size="sm" variant="ghost" onClick={() => update({ keyError: undefined })}>
              Отменить импорт
            </Button>
          )}
        </div>
      )}
      <SecretInput
        id="device-account-totp"
        label="TOTP пользователя"
        value={user.totp}
        onChange={(totp) => update({ totp })}
        placeholder="otpauth:// или секрет Base32"
      />
    </>
  );
}
