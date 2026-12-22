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
}

const selectClass =
  "h-9 w-full rounded-md border border-input bg-background px-2 text-sm focus-visible:outline-2 focus-visible:outline-ring";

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
}: Props) {
  const { accounts } = device;
  const user = accounts.find((row) => row.id === active) ?? accounts[0];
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
    setDevice({ ...device, accounts: [...accounts, next] });
    select(next.id);
  };
  const remove = () => {
    const remaining = accounts.filter((a) => a.id !== user.id);
    if (!remaining.length) return;
    setDevice({ ...device, accounts: remaining });
    select(remaining[0].id);
  };
  const error = validate ? accountError(user) : undefined;
  return (
    <section className="space-y-3" aria-label="Доступ к устройству">
      <div className="grid gap-3 sm:grid-cols-[2fr_3fr]">
        <Field label="Устройство" htmlFor="device-type">
          <select
            id="device-type"
            className={selectClass}
            value={device.type}
            onChange={(event) => setDevice({ ...device, type: event.target.value })}
          >
            {DEVICE_TYPES.map((type) => (
              <option key={type}>{type}</option>
            ))}
          </select>
        </Field>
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
                    validate && accountError(row) && "text-destructive",
                  )}
                >
                  <UserRound className="size-3.5 shrink-0" aria-hidden />
                  <span className="max-w-36 truncate">{row.username || `Пользователь ${i + 1}`}</span>
                  <span className="text-[11px] opacity-70">
                    {row.protocol}
                    {row.port && " · " + row.port}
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
                  autoComplete="off"
                  spellCheck={false}
                  placeholder="admin"
                  value={user.username}
                  onChange={(e) => update({ username: e.target.value })}
                />
              </Field>
              <Field label="Протокол" htmlFor="device-protocol">
                <select
                  id="device-protocol"
                  className={selectClass}
                  value={user.protocol}
                  onChange={(event) => {
                    const protocol = event.target.value;
                    update({ protocol, port: PORTS[protocol], keyError: undefined });
                  }}
                >
                  {Object.keys(PORTS).map((protocol) => (
                    <option disabled={Boolean(user.privateKey) && protocol !== "SSH"} key={protocol}>
                      {protocol}
                    </option>
                  ))}
                </select>
              </Field>
              <Field label="Порт" htmlFor="device-port">
                <Input
                  id="device-port"
                  inputMode="numeric"
                  autoComplete="off"
                  value={user.port}
                  onChange={(e) => update({ port: e.target.value })}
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
              (removeId === user.id ? (
                <div className="flex items-center justify-between gap-2 text-xs">
                  <span className="min-w-0 break-all">
                    Удалить доступ {user.username || "пользователя"} вместе с его секретами?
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
        placeholder={user.protocol === "SSH" ? "Необязательно при входе по ключу" : "Пароль пользователя"}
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
    </>
  );
}
