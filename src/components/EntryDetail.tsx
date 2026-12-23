import { EntrySymbol } from "./EntrySymbol";
import { SecretsPaused, useDisclosure } from "../hooks/useDisclosure";
import { useContext, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import {
  AlertTriangle,
  Check,
  Copy,
  Download,
  ExternalLink,
  Eye,
  EyeOff,
  History,
  KeyRound,
  Server,
  Star,
  ChevronDown,
  FileKey,
  Paperclip,
  Pencil,
  Trash2,
  Upload,
} from "lucide-react";

import { accessLabel, isDeviceField, readDevice, type Device } from "../lib/device";
import { useTotp } from "../hooks/useTotp";
import { cn } from "../lib/cn";
import { formatBytes, formatDate, formatTotp, groupPathLabel } from "../lib/format";
import {
  fieldByKey,
  formatAddress,
  formatCardNumber,
  groupOfKey,
  isTypedFieldKey,
  maskCardNumber,
} from "../lib/entryTypes";
import { SEED_PHRASE_KEY, type CustomField, type EntryDetail as EntryDetailDto } from "../lib/types";
import { TotpRing } from "./TotpRing";
import { WalletAddresses } from "./WalletAddresses";
import { Button } from "./ui/Button";
import { Skeleton } from "./ui/Skeleton";

interface EntryDetailProps {
  detail: EntryDetailDto | null;
  loading: boolean;
  vaultId: string | null;
  vaultName: string;
  accessId?: string;
  syncing?: boolean;
  onFavorite?: () => void;
  favoriteBusy?: boolean;
  onEdit: (accessId?: string) => void;
  onDelete: () => void;
  onRecover: () => void;
  onCopy: (value: string, label: string, secret: boolean) => void;
  onOpenUrl: (url: string) => void;
  onAddAttachment: () => void;
  onExportAttachment: (name: string) => void;
  onRemoveAttachment: (name: string) => void;
  onRestore: (index: number) => void;
}

export function EntryDetail(props: EntryDetailProps) {
  return (
    <SecretsPaused.Provider value={Boolean(props.syncing)}>
      <EntryBody {...props} />
    </SecretsPaused.Provider>
  );
}

function EntryBody({
  detail,
  loading,
  vaultId,
  vaultName,
  accessId,
  syncing,
  onFavorite,
  favoriteBusy,
  onEdit,
  onDelete,
  onRecover,
  onCopy,
  onOpenUrl,
  onAddAttachment,
  onExportAttachment,
  onRemoveAttachment,
  onRestore,
}: EntryDetailProps) {
  const [selectedAccess, setActive] = useState(accessId ?? "1");
  if (loading && !detail) {
    return (
      <div className="flex-1 space-y-4 p-6">
        <Skeleton className="h-7 w-1/3" />
        <Skeleton className="h-4 w-1/4" />
        <div className="space-y-3 pt-4">
          <Skeleton className="h-9 w-full" />
          <Skeleton className="h-9 w-full" />
          <Skeleton className="h-9 w-full" />
        </div>
      </div>
    );
  }

  if (!detail || !vaultId) {
    return (
      <div className="flex flex-1 flex-col items-center justify-center gap-2 px-6 text-center">
        <KeyRound className="h-9 w-9 text-muted-foreground" aria-hidden="true" />
        <p className="text-sm font-medium">Выберите запись</p>
        <p className="max-w-xs text-xs leading-relaxed text-muted-foreground">
          Нажмите на запись в списке слева, чтобы увидеть её поля и вложения.
        </p>
      </div>
    );
  }

  const path = groupPathLabel(detail.groupPath, vaultName);
  const typedFields = detail.customFields.filter((field) => isTypedFieldKey(field.key));
  const device = detail.kind === "server" ? readDevice(detail.username, detail.password, detail.customFields) : null;
  const active = selectedAccess && !device?.accounts.some((user) => user.id === selectedAccess) ? "" : selectedAccess;
  const otherCustomFields = detail.customFields.filter(
    (field) => !isTypedFieldKey(field.key) && !(device && isDeviceField(field.key)),
  );
  const cardFields = typedFields.filter((field) => groupOfKey(field.key) === "card");
  const addressFields = typedFields.filter((field) => groupOfKey(field.key) === "address");
  const cryptoFields = typedFields.filter((field) => groupOfKey(field.key) === "crypto");
  const seedField = cryptoFields.find((field) => field.key === SEED_PHRASE_KEY);
  const walletFields = cryptoFields.filter((field) => field.key !== SEED_PHRASE_KEY);

  return (
    <article aria-busy={syncing} inert={syncing} className="entry-detail min-w-0 flex-1 overflow-y-auto">
      <div className="mx-auto max-w-2xl px-[clamp(16px,5cqw,32px)] py-6">
        <header className="entry-title flex items-start gap-3">
          <EntrySymbol kind={detail.kind} title={detail.title} large />
          <div className="min-w-0 flex-1">
            <h2 className="text-[22px] leading-tight font-semibold tracking-tight break-words">{detail.title || "Без названия"}</h2>
            <p className="mt-1 truncate text-xs text-muted-foreground" title={path}>
              {path}
            </p>
            {detail.tags.length > 0 ? (
              <ul className="mt-2 flex flex-wrap gap-1.5">
                {detail.tags.map((tag) => (
                  <li
                    key={tag}
                    className="rounded-sm bg-secondary px-1.5 py-0.5 text-[11px] font-medium text-secondary-foreground"
                  >
                    {tag}
                  </li>
                ))}
              </ul>
            ) : null}
          </div>
          <div className="flex shrink-0 items-center gap-1">
            {onFavorite && !detail.inRecycleBin && (
              <Button
                variant="ghost"
                size="icon"
                disabled={favoriteBusy}
                aria-label={detail.favorite ? "Убрать из избранного" : "Добавить в избранное"}
                title={detail.favorite ? "Убрать из избранного" : "Добавить в избранное"}
                aria-pressed={Boolean(detail.favorite)}
                onClick={onFavorite}
              >
                <Star className={cn("size-4", detail.favorite && "fill-current text-amber-500")} aria-hidden />
              </Button>
            )}
            <Button variant="secondary" size="sm" onClick={() => onEdit(device ? active || undefined : undefined)}>
              <Pencil className="h-3.5 w-3.5" aria-hidden="true" />
              Изменить
            </Button>
            <Button variant="ghost" size="icon" onClick={onDelete} aria-label="Удалить запись" title="Удалить запись">
              <Trash2 className="h-4 w-4 text-destructive" aria-hidden="true" />
            </Button>
          </div>
        </header>

        {detail.expired ? (
          <Banner tone="warning" icon={<AlertTriangle className="h-4 w-4" aria-hidden="true" />}>
            Срок действия записи истёк {detail.expiresAt !== null ? formatDate(detail.expiresAt) : ""}. Пароль стоит
            обновить.
          </Banner>
        ) : null}
        {detail.inRecycleBin ? (
          <div className="flex items-center justify-between gap-2 rounded-md bg-muted px-3 py-2 text-sm">
            <span>Запись в корзине. Удаление отсюда окончательное.</span>
            <Button variant="secondary" size="sm" onClick={onRecover}>
              Восстановить в…
            </Button>
          </div>
        ) : null}

        {device && (
          <DeviceSection
            key={detail.id + ":" + device.accounts.length}
            device={device}
            active={active}
            onActive={setActive}
            match={accessId}
            vaultId={vaultId}
            entryId={detail.id}
            host={detail.url}
            onCopy={onCopy}
          />
        )}
        {(!device || detail.totp || otherCustomFields.length > 0) && (
          <dl className="mt-5 divide-y divide-border rounded-lg border border-border">
            {!device && (
              <>
                <FieldRow
                  label="Логин"
                  value={detail.username}
                  onCopy={() => onCopy(detail.username, "Логин", false)}
                />
                <FieldRow
                  label="Пароль"
                  value={detail.password}
                  secret
                  onCopy={() => onCopy(detail.password, "Пароль", true)}
                />
                <FieldRow
                  label="Сайт"
                  value={detail.url}
                  onCopy={() => onCopy(detail.url, "Ссылка", false)}
                  onOpen={detail.url ? () => onOpenUrl(detail.url) : undefined}
                />
              </>
            )}
            <TotpRow vaultId={vaultId} entryId={detail.id} enabled={detail.totp !== null} onCopy={onCopy} />
            {otherCustomFields.map((field) => (
              <FieldRow
                key={field.key}
                label={field.key}
                value={field.value}
                secret={field.protected}
                onCopy={() => onCopy(field.value, field.key, field.protected)}
              />
            ))}
          </dl>
        )}

        {detail.notes ? (
          <section className="mt-5">
            <div className="mb-1.5 flex items-center justify-between">
              <h3 className="text-xs font-medium text-muted-foreground">Заметки</h3>
              <CopyButton label="Заметки" onCopy={() => onCopy(detail.notes, "Заметки", true)} />
            </div>
            {/* В заметках встречаются длинные строки без пробелов — их нужно переносить. */}
            <p className="rounded-lg border border-border bg-card px-3 py-2.5 text-sm leading-relaxed whitespace-pre-wrap [overflow-wrap:anywhere]">
              {detail.notes}
            </p>
          </section>
        ) : null}

        {cardFields.length > 0 ? <CardSection fields={cardFields} onCopy={onCopy} /> : null}

        {addressFields.length > 0 ? <AddressSection fields={addressFields} onCopy={onCopy} /> : null}

        {seedField ? (
          <SeedPhraseSection value={seedField.value} onCopy={() => onCopy(seedField.value, "Seed-фраза", true)} />
        ) : null}

        {walletFields.length > 0 ? (
          <section className="mt-5">
            <h3 className="mb-1.5 text-xs font-medium text-muted-foreground">Кошелёк</h3>
            <dl className="divide-y divide-border rounded-lg border border-border">
              {walletFields.map((field) => (
                <FieldRow
                  key={field.key}
                  label={fieldByKey(field.key)?.label ?? field.key}
                  value={field.value}
                  secret={field.protected}
                  onCopy={() => onCopy(field.value, fieldByKey(field.key)?.label ?? field.key, field.protected)}
                />
              ))}
            </dl>
          </section>
        ) : null}

        <section className="mt-5">
          <div className="mb-1.5 flex items-center justify-between">
            <h3 className="text-xs font-medium text-muted-foreground">Вложения</h3>
            <Button variant="ghost" size="sm" onClick={onAddAttachment}>
              <Upload className="h-3.5 w-3.5" aria-hidden="true" />
              Добавить файл
            </Button>
          </div>
          {detail.attachments.length === 0 ? (
            <p className="rounded-lg border border-dashed border-border px-3 py-4 text-center text-xs text-muted-foreground">
              Файлов нет. Сюда можно положить резервные коды, ключи и документы — они хранятся внутри базы.
            </p>
          ) : (
            <ul className="divide-y divide-border rounded-lg border border-border">
              {detail.attachments.map((attachment) => (
                <li key={attachment.name} className="flex items-center gap-2 px-3 py-2">
                  <Paperclip className="h-4 w-4 shrink-0 text-muted-foreground" aria-hidden="true" />
                  <span className="min-w-0 flex-1 truncate text-sm">{attachment.name}</span>
                  <span className="shrink-0 font-mono text-xs text-muted-foreground tabular-nums">
                    {formatBytes(attachment.size)}
                  </span>
                  <Button
                    variant="ghost"
                    size="icon"
                    onClick={() => onExportAttachment(attachment.name)}
                    aria-label={`Сохранить «${attachment.name}» на диск`}
                    title="Сохранить на диск"
                  >
                    <Download className="h-4 w-4" aria-hidden="true" />
                  </Button>
                  <Button
                    variant="ghost"
                    size="icon"
                    onClick={() => onRemoveAttachment(attachment.name)}
                    aria-label={`Удалить вложение «${attachment.name}»`}
                    title="Удалить вложение"
                  >
                    <Trash2 className="h-4 w-4 text-destructive" aria-hidden="true" />
                  </Button>
                </li>
              ))}
            </ul>
          )}
        </section>

        <section className="mt-5 grid grid-cols-2 gap-3 text-xs sm:grid-cols-3">
          <Meta label="Создана" value={formatDate(detail.created)} />
          <Meta label="Изменена" value={formatDate(detail.modified)} />
          {detail.expiresAt !== null ? <Meta label="Истекает" value={formatDate(detail.expiresAt)} /> : null}
        </section>

        {detail.history.length > 0 ? (
          <details className="mt-5 rounded-lg border border-border">
            <summary className="flex cursor-pointer items-center gap-2 px-3 py-2 text-xs font-medium text-muted-foreground select-none">
              <History className="h-3.5 w-3.5" aria-hidden="true" />
              История изменений ({detail.history.length})
            </summary>
            <ul className="divide-y divide-border border-t border-border">
              {detail.history.map((version) => (
                <li key={version.index} className="flex items-center gap-2 px-3 py-2 text-xs">
                  <span className="min-w-0 flex-1 truncate">
                    {formatDate(version.modified)} — {version.title || "Без названия"}
                  </span>
                  <Button variant="ghost" size="sm" onClick={() => onRestore(version.index)}>
                    Восстановить
                  </Button>
                </li>
              ))}
            </ul>
          </details>
        ) : null}
      </div>
    </article>
  );
}

function Banner({ tone, icon, children }: { tone: "warning" | "muted"; icon?: ReactNode; children: ReactNode }) {
  return (
    <div
      className={cn(
        "mt-3 flex items-start gap-2 rounded-md px-3 py-2 text-xs leading-relaxed",
        tone === "warning" ? "bg-warning/12 text-foreground" : "bg-muted text-muted-foreground",
      )}
    >
      {icon ? <span className="mt-0.5 text-warning">{icon}</span> : null}
      <span>{children}</span>
    </div>
  );
}

interface DeviceSectionProps {
  device: Device;
  active: string;
  onActive: (id: string) => void;
  match?: string;
  vaultId: string;
  entryId: string;
  host: string;
  onCopy: CopyHandler;
}

function DeviceSection({ device, host, onCopy, active, onActive, match, vaultId, entryId }: DeviceSectionProps) {
  const matched = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (match) matched.current?.scrollIntoView?.({ block: "nearest" });
  }, [match]);
  const protectedAddresses = new Set(device.protectedAddresses?.map((index) => device.addresses[index]));
  return (
    <section className="mt-5 space-y-3" aria-label="Доступы к устройству">
      <div className="flex items-center gap-3 rounded-lg border border-border bg-muted/40 px-3 py-2">
        <Server className="size-5 shrink-0 text-muted-foreground" aria-hidden />
        <div className="min-w-0 flex-1">
          <p className="text-xs text-muted-foreground">{device.protectedType ? "Устройство" : device.type}</p>
          <p className="break-all font-mono text-sm">{host}</p>
        </div>
        <CopyButton label="Адрес устройства" onCopy={() => onCopy(host, "Адрес устройства", false)} />
      </div>
      {device.addresses.length > 0 && (
        <dl className="divide-y divide-border rounded-lg border border-border">
          {device.addresses.map((address, index) => (
            <FieldRow
              key={index}
              label={`Адрес ${index + 2}`}
              value={address}
              secret={protectedAddresses.has(address)}
              onCopy={() => onCopy(address, "Адрес", protectedAddresses.has(address))}
            />
          ))}
        </dl>
      )}
      <h3 className="text-xs font-medium text-muted-foreground">Пользователи · {device.accounts.length}</h3>
      <div className="divide-y divide-border overflow-hidden rounded-lg border border-border">
        {device.accounts.map((user) => {
          const open = active === user.id;
          const hidden = (field: string) =>
            !!user.protectedFields?.includes(field) || (field === "Address" && protectedAddresses.has(user.address));
          const address = user.address || host;
          const context = [!hidden("Role") && user.role, !hidden("Environment") && user.environment]
            .filter(Boolean)
            .join(" · ");
          const protocol = [!hidden("Protocol") && user.protocol, !hidden("Port") && user.port]
            .filter(Boolean)
            .join(" · ");
          const rotation = user.rotateAt && !hidden("RotateAt") ? new Date(user.rotateAt + "T00:00:00") : null;
          const due = rotation && rotation <= new Date();
          return (
            <div key={user.id} ref={match === user.id ? matched : undefined}>
              <button
                type="button"
                className={cn(
                  "flex w-full items-center gap-2 px-3 py-3 text-left hover:bg-accent focus-visible:outline-ring focus-visible:-outline-offset-2",
                  open && "bg-muted/50",
                )}
                aria-expanded={open}
                onClick={() => onActive(open ? "" : user.id)}
              >
                <ChevronDown
                  className={cn("size-4 shrink-0 text-muted-foreground", !open && "-rotate-90")}
                  aria-hidden
                />
                <span className="min-w-0 flex-1">
                  <span className="block truncate text-sm font-medium">
                    {hidden("Username") ? "••••••" : user.username || "Без логина"}
                  </span>
                  <span className="block truncate text-xs text-muted-foreground">
                    {accessLabel(user)}
                    {context && " · " + context}
                  </span>
                  {due && <span className="block text-xs text-warning">Пора обновить доступ</span>}
                </span>
                {protocol && (
                  <span className="max-w-[42%] truncate rounded border border-border bg-background px-2 py-1 font-mono text-xs">
                    {protocol}
                  </span>
                )}
              </button>
              {open && (
                <dl className="divide-y divide-border border-t border-border">
                  {(
                    [
                      ["Username", "Логин", user.username],
                      ["Address", "Адрес доступа", address],
                      ["Protocol", "Протокол", hidden("Protocol") ? user.protocol : ""],
                      ["Port", "Порт", user.port],
                      ["Role", "Роль", user.role],
                      ["Environment", "Окружение", user.environment],
                      [
                        "RotateAt",
                        "Дата ротации",
                        rotation && !Number.isNaN(rotation.getTime())
                          ? rotation.toLocaleDateString("ru-RU")
                          : user.rotateAt,
                      ],
                    ] as const
                  ).map(([field, label, value]) => (
                    <FieldRow
                      key={field}
                      label={label}
                      value={value}
                      secret={hidden(field)}
                      onCopy={() => onCopy(value, label, hidden(field))}
                    />
                  ))}
                  {user.totp && (
                    <TotpRow vaultId={vaultId} entryId={entryId} accessId={user.id} enabled onCopy={onCopy} />
                  )}
                  <FieldRow
                    label="Пароль"
                    value={user.password}
                    secret
                    onCopy={() => onCopy(user.password, "Пароль", true)}
                  />
                  {user.privateKey && (
                    <div className="flex items-center gap-3 px-3 py-2">
                      <dt className="w-28 shrink-0 text-xs text-muted-foreground">SSH-ключ</dt>
                      <dd className="flex min-w-0 flex-1 items-center gap-1.5 text-xs">
                        <FileKey className="size-4" aria-hidden />
                        Приватный
                      </dd>
                      <CopyButton label="SSH-ключ" onCopy={() => onCopy(user.privateKey, "SSH-ключ", true)} />
                    </div>
                  )}
                  <FieldRow
                    label="Парольная фраза"
                    value={user.passphrase}
                    secret
                    onCopy={() => onCopy(user.passphrase, "Парольная фраза", true)}
                  />
                </dl>
              )}
            </div>
          );
        })}
      </div>
    </section>
  );
}

function Meta({ label, value }: { label: string; value: string }) {
  return (
    <div>
      <dt className="text-muted-foreground">{label}</dt>
      <dd className="mt-0.5 font-mono tabular-nums">{value}</dd>
    </div>
  );
}

interface FieldRowProps {
  label: string;
  value: string;
  secret?: boolean;
  onCopy: () => void;
  onOpen?: () => void;
}

function FieldRow({ label, value, secret = false, onCopy, onOpen }: FieldRowProps) {
  const [revealed, setRevealed] = useDisclosure();

  useLayoutEffect(() => {
    setRevealed(false);
  }, [value, label]);

  if (!value) return null;

  return (
    <div className="entry-field flex items-center gap-3 px-4 py-2.5">
      <dt className="w-28 shrink-0 truncate text-xs text-muted-foreground" title={label}>
        {label}
      </dt>
      <dd
        className={cn(
          "min-w-0 flex-1 text-sm break-all",
          secret && !revealed && "font-mono tracking-widest text-muted-foreground",
          secret && revealed && "font-mono",
        )}
      >
        {secret && !revealed ? "••••••••••••" : value}
      </dd>
      <div className="flex shrink-0 items-center gap-0.5">
        {secret ? (
          <Button
            variant="ghost"
            size="icon"
            onClick={() => setRevealed((current) => !current)}
            aria-label={revealed ? "Скрыть значение" : "Показать значение"}
            title={revealed ? "Скрыть" : "Показать"}
          >
            {revealed ? (
              <EyeOff className="h-4 w-4" aria-hidden="true" />
            ) : (
              <Eye className="h-4 w-4" aria-hidden="true" />
            )}
          </Button>
        ) : null}
        {onOpen ? (
          <Button
            variant="ghost"
            size="icon"
            onClick={onOpen}
            aria-label="Открыть в браузере"
            title="Открыть в браузере"
          >
            <ExternalLink className="h-4 w-4" aria-hidden="true" />
          </Button>
        ) : null}
        <CopyButton label={label} onCopy={onCopy} />
      </div>
    </div>
  );
}

/** Кнопка копирования с подтверждением: на 1,5 секунды показывает галочку. */
function CopyButton({ label, onCopy }: { label: string; onCopy: () => void }) {
  const [copied, setCopied] = useState(false);

  useEffect(() => {
    if (!copied) return;
    const timer = window.setTimeout(() => setCopied(false), 1500);
    return () => window.clearTimeout(timer);
  }, [copied]);

  return (
    <Button
      variant="ghost"
      size="icon"
      onClick={() => {
        onCopy();
        setCopied(true);
      }}
      aria-label={`Скопировать: ${label}`}
      title="Скопировать"
    >
      {copied ? (
        <Check className="h-4 w-4 text-success" aria-hidden="true" />
      ) : (
        <Copy className="h-4 w-4" aria-hidden="true" />
      )}
    </Button>
  );
}

type CopyHandler = (value: string, label: string, secret: boolean) => void;

function typedLabel(field: CustomField): string {
  return fieldByKey(field.key)?.label ?? field.key;
}

function CardSection({ fields, onCopy }: { fields: CustomField[]; onCopy: CopyHandler }) {
  const number = fields.find((field) => field.key === "Card number");
  const rest = fields.filter((field) => field.key !== "Card number");

  return (
    <section className="mt-5">
      <h3 className="mb-1.5 text-xs font-medium text-muted-foreground">Банковская карта</h3>
      <dl className="divide-y divide-border rounded-lg border border-border">
        {number ? (
          <CardNumberRow value={number.value} onCopy={() => onCopy(number.value, "Номер карты", true)} />
        ) : null}
        {rest.map((field) => (
          <FieldRow
            key={field.key}
            label={typedLabel(field)}
            value={field.value}
            secret={field.protected}
            onCopy={() => onCopy(field.value, typedLabel(field), field.protected)}
          />
        ))}
      </dl>
    </section>
  );
}

/** Номер карты: по умолчанию видны только последние 4 цифры. */
function CardNumberRow({ value, onCopy }: { value: string; onCopy: () => void }) {
  const [revealed, setRevealed] = useDisclosure();

  useLayoutEffect(() => {
    setRevealed(false);
  }, [value]);

  return (
    <div className="entry-field flex items-center gap-3 px-4 py-2.5">
      <dt className="w-28 shrink-0 truncate text-xs text-muted-foreground">Номер карты</dt>
      <dd className="min-w-0 flex-1 font-mono text-sm tracking-wider break-all">
        {revealed ? formatCardNumber(value) : maskCardNumber(value)}
      </dd>
      <div className="flex shrink-0 items-center gap-0.5">
        <Button
          variant="ghost"
          size="icon"
          onClick={() => setRevealed((current) => !current)}
          aria-label={revealed ? "Скрыть номер карты" : "Показать номер карты"}
          title={revealed ? "Скрыть" : "Показать"}
        >
          {revealed ? (
            <EyeOff className="h-4 w-4" aria-hidden="true" />
          ) : (
            <Eye className="h-4 w-4" aria-hidden="true" />
          )}
        </Button>
        <CopyButton label="Номер карты" onCopy={onCopy} />
      </div>
    </div>
  );
}

function AddressSection({ fields, onCopy }: { fields: CustomField[]; onCopy: CopyHandler }) {
  const values: Record<string, string> = {};
  for (const field of fields) values[field.key] = field.value;
  const formatted = formatAddress(values);

  return (
    <section className="mt-5">
      <div className="mb-1.5 flex items-center justify-between">
        <h3 className="text-xs font-medium text-muted-foreground">Адрес</h3>
        <Button
          variant="ghost"
          size="sm"
          onClick={() =>
            onCopy(
              formatted,
              "Адрес",
              fields.some((field) => field.protected),
            )
          }
        >
          <Copy className="h-3.5 w-3.5" aria-hidden="true" />
          Скопировать адрес
        </Button>
      </div>
      <dl className="divide-y divide-border rounded-lg border border-border">
        {fields.map((field) => (
          <FieldRow
            key={field.key}
            label={typedLabel(field)}
            value={field.value}
            secret={field.protected}
            onCopy={() => onCopy(field.value, typedLabel(field), field.protected)}
          />
        ))}
      </dl>
    </section>
  );
}

function SeedPhraseSection({ value, onCopy }: { value: string; onCopy: () => void }) {
  const [revealed, setRevealed] = useDisclosure();

  useLayoutEffect(() => {
    setRevealed(false);
  }, [value]);

  const words = value.split(/\s+/).filter(Boolean);

  return (
    <section className="mt-5">
      <div className="mb-1.5 flex items-center justify-between">
        <h3 className="text-xs font-medium text-muted-foreground">Seed-фраза · {words.length} слов</h3>
        <div className="flex items-center gap-1">
          <Button
            variant="ghost"
            size="sm"
            onClick={() => setRevealed((current) => !current)}
            aria-label={revealed ? "Скрыть seed-фразу" : "Показать seed-фразу"}
          >
            {revealed ? (
              <EyeOff className="h-3.5 w-3.5" aria-hidden="true" />
            ) : (
              <Eye className="h-3.5 w-3.5" aria-hidden="true" />
            )}
            {revealed ? "Скрыть" : "Показать"}
          </Button>
          <Button variant="ghost" size="sm" onClick={onCopy} aria-label="Скопировать seed-фразу">
            <Copy className="h-3.5 w-3.5" aria-hidden="true" />
            Скопировать
          </Button>
        </div>
      </div>
      {revealed ? (
        <ol className="grid grid-cols-2 gap-x-4 gap-y-1 rounded-lg border border-border bg-card p-3 sm:grid-cols-3">
          {words.map((word, index) => (
            <li key={index} className="flex items-baseline gap-2 font-mono text-sm">
              <span className="w-5 shrink-0 text-right text-xs text-muted-foreground tabular-nums">{index + 1}</span>
              <span>{word}</span>
            </li>
          ))}
        </ol>
      ) : (
        <p
          aria-label="Seed-фраза скрыта"
          className="rounded-lg border border-border bg-card px-3 py-2.5 font-mono text-sm tracking-widest text-muted-foreground"
        >
          {"•".repeat(Math.min(words.length, 24) * 5)}
        </p>
      )}
      <p className="mt-1.5 text-xs leading-relaxed text-muted-foreground">
        Фраза даёт полный доступ к кошельку. Время очистки буфера задаётся в настройках.
      </p>
      <WalletAddresses phrase={value} />
    </section>
  );
}

function TotpRow({
  accessId,
  vaultId,
  entryId,
  enabled,
  onCopy,
}: {
  vaultId: string;
  entryId: string;
  accessId?: string;
  enabled: boolean;
  onCopy: (value: string, label: string, secret: boolean) => void;
}) {
  const paused = useContext(SecretsPaused);
  const { code, error } = useTotp(vaultId, entryId, enabled && !paused, accessId);

  if (!enabled) return null;

  return (
    <div className="entry-field flex items-center gap-3 bg-primary/5 px-4 py-2.5">
      <dt className="w-28 shrink-0 text-xs font-medium text-muted-foreground">{accessId ? "TOTP доступа" : "TOTP"}</dt>
      <dd className="min-w-0 flex-1">
        {paused ? (
          <Skeleton className="h-7 w-24" />
        ) : error ? (
          <span className="text-sm text-destructive">{error}</span>
        ) : code ? (
          <span className="flex items-center gap-2">
            <span className="font-mono text-lg font-semibold tracking-wider tabular-nums">{formatTotp(code.code)}</span>
            <TotpRing remaining={code.remaining} period={code.period} />
            <span className="font-mono text-xs text-muted-foreground tabular-nums">{code.remaining} с</span>
          </span>
        ) : (
          <Skeleton className="h-5 w-24" />
        )}
      </dd>
      <Button
        variant="ghost"
        size="icon"
        onClick={() => code && onCopy(code.code, "Код TOTP", true)}
        disabled={!code || paused}
        aria-label={accessId ? "Скопировать код TOTP доступа" : "Скопировать код TOTP"}
        title="Скопировать"
      >
        <Copy className="h-4 w-4" aria-hidden="true" />
      </Button>
    </div>
  );
}
