import { backendMessage } from "../../i18n/messages";
import { useLanguage, LanguageSelect } from "../../i18n/LanguageSelect";
import { locale } from "../../i18n/language";
import { t } from "./i18n";
import { useCallback, useEffect, useState, type FormEvent } from "react";

// --- Обмен с сервером ---

async function api<T>(path: string, init?: RequestInit): Promise<T> {
  const response = await fetch(`/admin/api/${path}`, {
    ...init,
    credentials: "same-origin",
    headers: { "content-type": "application/json", "x-admin-request": "1" },
  });
  if (!response.ok) {
    const body = (await response.json().catch(() => null)) as { error?: { message?: string } } | null;
    throw new Error(body?.error?.message ?? t("Ошибка {0}", response.status));
  }
  return response.status === 204 ? (undefined as T) : ((await response.json()) as T);
}

// --- WebAuthn: преобразование между JSON сервера и объектами браузера ---

function toBuffer(value: string): ArrayBuffer {
  const padded = value.replace(/-/g, "+").replace(/_/g, "/");
  const binary = atob(padded + "=".repeat((4 - (padded.length % 4)) % 4));
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i += 1) bytes[i] = binary.charCodeAt(i);
  return bytes.buffer;
}

function toBase64Url(buffer: ArrayBuffer): string {
  const bytes = new Uint8Array(buffer);
  let binary = "";
  for (const byte of bytes) binary += String.fromCharCode(byte);
  return btoa(binary).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

interface ChallengeJson {
  publicKey?: Record<string, unknown>;
  challenge: string;
  user?: { id: string };
  excludeCredentials?: { id: string; transports?: AuthenticatorTransport[] }[];
  allowCredentials?: { id: string; transports?: AuthenticatorTransport[] }[];
}

function descriptor(item: { id: string; transports?: AuthenticatorTransport[] }): PublicKeyCredentialDescriptor {
  return { type: "public-key", id: toBuffer(item.id), transports: item.transports };
}

function creationOptions(json: ChallengeJson): PublicKeyCredentialCreationOptions {
  const options = (json.publicKey ?? json) as unknown as PublicKeyCredentialCreationOptions & ChallengeJson;
  return {
    ...options,
    challenge: toBuffer(options.challenge),
    user: { ...options.user!, id: toBuffer(options.user!.id) },
    excludeCredentials: (options.excludeCredentials ?? []).map(descriptor),
  };
}

function requestOptions(json: ChallengeJson): PublicKeyCredentialRequestOptions {
  const options = (json.publicKey ?? json) as unknown as PublicKeyCredentialRequestOptions & ChallengeJson;
  return {
    ...options,
    challenge: toBuffer(options.challenge),
    allowCredentials: (options.allowCredentials ?? []).map(descriptor),
  };
}

function credentialToJson(credential: PublicKeyCredential): unknown {
  const response = credential.response as AuthenticatorAttestationResponse & AuthenticatorAssertionResponse;
  return {
    id: credential.id,
    rawId: toBase64Url(credential.rawId),
    type: credential.type,
    authenticatorAttachment: credential.authenticatorAttachment ?? undefined,
    clientExtensionResults: credential.getClientExtensionResults(),
    response: {
      clientDataJSON: toBase64Url(response.clientDataJSON),
      attestationObject: "attestationObject" in response ? toBase64Url(response.attestationObject) : undefined,
      authenticatorData: "authenticatorData" in response ? toBase64Url(response.authenticatorData) : undefined,
      signature: "signature" in response ? toBase64Url(response.signature) : undefined,
      userHandle: response.userHandle ? toBase64Url(response.userHandle) : undefined,
    },
  };
}

// --- Типы данных ---

interface Me {
  id: string;
  email: string;
  role: "viewer" | "operator" | "admin";
}

interface Quotas {
  maxDevices: number;
  maxVaults: number;
  maxVaultBytes: number;
  maxRevisions: number;
  retentionDays: number;
}

interface Settings {
  registration: "open" | "invite" | "closed";
  emailVerification: boolean;
  plansEnabled: boolean;
  defaultPlan: string;
  maintenance: boolean;
  features: { passkeyLogin: boolean; webUi: boolean; mobileSync: boolean; twoFactor: boolean };
  rateLimits: { authPerMinute: number; uploadPerMinute: number };
}

interface Plan {
  id: string;
  name: string;
  quotas: Quotas;
}

interface Stats {
  users: { total: number; new7d: number; new30d: number; active30d: number; blocked: number };
  devices: { total: number; active: number; revoked: number; byPlatform: [string, number][] };
  storage: { vaults: number; revisions: number; bytes: number; bytes7d: number };
  traffic: { day: string; uploads: number; downloads: number; bytesIn: number; bytesOut: number }[];
  reliability: { uploads30d: number; conflicts30d: number; failedLogins30d: number };
  plans: { plan: string; users: number }[];
  plansEnabled: boolean;
}

interface UserRow {
  id: string;
  status: string;
  plan: string;
  emailVerified: boolean;
  createdAt: string;
  lastLoginAt: string | null;
  vaults: number;
  devices: number;
  bytes: number;
}

interface AuditRow {
  id: number;
  admin: string | null;
  action: string;
  params: unknown;
  createdAt: string;
}

const RANK = { viewer: 0, operator: 1, admin: 2 } as const;
const quotaFields = (): [keyof Quotas, string][] => [
  ["maxDevices", t("Устройств")],
  ["maxVaults", t("Баз")],
  ["maxVaultBytes", t("Размер базы, байт")],
  ["maxRevisions", t("Ревизий")],
  ["retentionDays", t("Срок хранения, дней")],
];

function bytes(value: number): string {
  if (value < 1024) return t("{0} Б", value);
  if (value < 1024 * 1024) return t("{0} КБ", (value / 1024).toFixed(1));
  if (value < 1024 ** 3) return t("{0} МБ", (value / 1024 ** 2).toFixed(1));
  return t("{0} ГБ", (value / 1024 ** 3).toFixed(2));
}

function date(value: string | null): string {
  return value ? new Date(value).toLocaleString(locale()) : "—";
}

function useError(): [string | null, (cause: unknown) => void, () => void] {
  const [error, setError] = useState<string | null>(null);
  const show = useCallback((cause: unknown) => setError(cause instanceof Error ? cause.message : String(cause)), []);
  return [error && backendMessage(error), show, () => setError(null)];
}

// --- Вход и регистрация ---

function LoginScreen({ onDone }: { onDone: () => Promise<void> }) {
  const [email, setEmail] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, showError, clearError] = useError();

  const login = async (event: FormEvent) => {
    event.preventDefault();
    setBusy(true);
    clearError();
    try {
      const challenge = await api<ChallengeJson>("auth/login/begin", {
        method: "POST",
        body: JSON.stringify({ email }),
      });
      const credential = (await navigator.credentials.get({
        publicKey: requestOptions(challenge),
      })) as PublicKeyCredential | null;
      if (!credential) throw new Error(t("Вход отменён"));
      await api("auth/login/finish", {
        method: "POST",
        body: JSON.stringify({ email, credential: credentialToJson(credential) }),
      });
      await onDone();
    } catch (cause) {
      showError(cause);
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="center">
      <form className="card stack" onSubmit={(event) => void login(event)}>
        <div>
          <LanguageSelect />
          <h1>Passmanager Sync</h1>
          <p>{t("Вход в админ-панель по passkey.")}</p>
        </div>
        {error ? <div className="error">{error}</div> : null}
        <input
          type="email"
          value={email}
          onChange={(e) => setEmail(e.target.value)}
          placeholder={t("Почта администратора")}
          required
          autoFocus
        />
        <button className="primary" type="submit" disabled={busy}>
          {busy ? t("Ожидаем passkey…") : t("Войти по passkey")}
        </button>
      </form>
    </div>
  );
}

function RegisterScreen({ token, onDone }: { token: string; onDone: () => void }) {
  const [busy, setBusy] = useState(false);
  const [done, setDone] = useState(false);
  const [error, showError] = useError();

  const register = async () => {
    setBusy(true);
    try {
      const challenge = await api<ChallengeJson>("auth/register/begin", {
        method: "POST",
        body: JSON.stringify({ token }),
      });
      const credential = (await navigator.credentials.create({
        publicKey: creationOptions(challenge),
      })) as PublicKeyCredential | null;
      if (!credential) throw new Error(t("Регистрация отменена"));
      await api("auth/register/finish", {
        method: "POST",
        body: JSON.stringify({ token, credential: credentialToJson(credential) }),
      });
      setDone(true);
    } catch (cause) {
      showError(cause);
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="center">
      <div className="card stack">
        <div>
          <LanguageSelect />
          <h1>{t("Регистрация passkey")}</h1>
          <p>{t("Одноразовый токен действует 24 часа.")}</p>
        </div>
        {error ? <div className="error">{error}</div> : null}
        {done ? (
          <button className="primary" onClick={onDone}>
            {t("Passkey зарегистрирован — перейти ко входу")}
          </button>
        ) : (
          <button className="primary" onClick={() => void register()} disabled={busy}>
            {busy ? t("Ожидаем passkey…") : t("Создать passkey")}
          </button>
        )}
      </div>
    </div>
  );
}

// --- Разделы панели ---

function Stat({ label, value }: { label: string; value: string | number }) {
  return (
    <div className="stat">
      <b>{value}</b>
      <span>{label}</span>
    </div>
  );
}

function StatsTab() {
  const [stats, setStats] = useState<Stats | null>(null);
  const [error, showError] = useError();
  useEffect(() => {
    api<Stats>("stats").then(setStats).catch(showError);
  }, [showError]);
  if (error) return <div className="error">{error}</div>;
  if (!stats) return <p className="muted">{t("Загрузка…")}</p>;

  return (
    <>
      <section>
        <h2>{t("Пользователи")}</h2>
        <div className="cards">
          <Stat label={t("всего")} value={stats.users.total} />
          <Stat label={t("новых за 7 дней")} value={stats.users.new7d} />
          <Stat label={t("новых за 30 дней")} value={stats.users.new30d} />
          <Stat label={t("активных за 30 дней")} value={stats.users.active30d} />
          <Stat label={t("заблокировано")} value={stats.users.blocked} />
        </div>
      </section>
      <section>
        <h2>{t("Устройства")}</h2>
        <div className="cards">
          <Stat label={t("всего")} value={stats.devices.total} />
          <Stat label={t("активных")} value={stats.devices.active} />
          <Stat label={t("отозвано")} value={stats.devices.revoked} />
          {stats.devices.byPlatform.map(([platform, count]) => (
            <Stat key={platform || "unknown"} label={platform || t("не указана")} value={count} />
          ))}
        </div>
      </section>
      <section>
        <h2>{t("Базы и хранилище")}</h2>
        <div className="cards">
          <Stat label={t("баз")} value={stats.storage.vaults} />
          <Stat label={t("ревизий")} value={stats.storage.revisions} />
          <Stat label={t("занято")} value={bytes(stats.storage.bytes)} />
          <Stat label={t("прирост за 7 дней")} value={bytes(stats.storage.bytes7d)} />
        </div>
      </section>
      <section>
        <h2>{t("Надёжность за 30 дней")}</h2>
        <div className="cards">
          <Stat label={t("отправок ревизий")} value={stats.reliability.uploads30d} />
          <Stat label={t("конфликтов")} value={stats.reliability.conflicts30d} />
          <Stat label={t("неудачных входов")} value={stats.reliability.failedLogins30d} />
        </div>
      </section>
      <section>
        <h2>{t("Тарифы")} {stats.plansEnabled ? "" : t("(выключены: действует план по умолчанию)")}</h2>
        <div className="cards">
          {stats.plans.map((plan) => (
            <Stat key={plan.plan} label={plan.plan} value={plan.users} />
          ))}
        </div>
      </section>
      <section>
        <h2>{t("Трафик за 14 дней")}</h2>
        {stats.traffic.length === 0 ? (
          <p className="muted">{t("Данных пока нет.")}</p>
        ) : (
          <table>
            <thead>
              <tr>
                <th>{t("День")}</th>
                <th>{t("Отправок")}</th>
                <th>{t("Скачиваний")}</th>
                <th>{t("Принято")}</th>
                <th>{t("Отдано")}</th>
              </tr>
            </thead>
            <tbody>
              {stats.traffic.map((day) => (
                <tr key={day.day}>
                  <td>{day.day}</td>
                  <td>{day.uploads}</td>
                  <td>{day.downloads}</td>
                  <td>{bytes(day.bytesIn)}</td>
                  <td>{bytes(day.bytesOut)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </section>
    </>
  );
}

export function ConfigTab({ me, plans }: { me: Me; plans: Plan[] }) {
  const [settings, setSettings] = useState<Settings | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, showError] = useError();
  const [saved, setSaved] = useState(false);
  const canEdit = RANK[me.role] >= RANK.operator;

  useEffect(() => {
    api<Settings>("config").then(setSettings).catch(showError);
  }, [showError]);

  const save = async () => {
    if (!settings) return;
    setBusy(true);
    setSaved(false);
    try {
      setSettings(await api<Settings>("config", { method: "PUT", body: JSON.stringify(settings) }));
      setSaved(true);
    } catch (cause) {
      showError(cause);
    } finally {
      setBusy(false);
    }
  };

  if (error) return <div className="error">{error}</div>;
  if (!settings) return <p className="muted">{t("Загрузка…")}</p>;

  const feature = (key: keyof Settings["features"], label: string) => (
    <label className="check" key={key}>
      <input type="checkbox" checked={settings.features[key]} disabled />
      {label}
    </label>
  );

  return (
    <section className="stack">
      <h2>{t("Конфигурация сервера")}</h2>
      <div className="form-grid">
        <label className="field">
          {t("Регистрация")}
          <select
            value={settings.registration}
            disabled={!canEdit}
            onChange={(e) => setSettings({ ...settings, registration: e.target.value as Settings["registration"] })}
          >
            <option value="open">{t("Открыта")}</option>
            <option value="invite" disabled>
              {t("По приглашениям (пока недоступно)")}
            </option>
            <option value="closed">{t("Закрыта")}</option>
          </select>
        </label>
        <label className="field">
          {t("План по умолчанию (когда тарифы выключены)")}
          <select
            value={settings.defaultPlan}
            disabled={!canEdit}
            onChange={(e) => setSettings({ ...settings, defaultPlan: e.target.value })}
          >
            {plans.map((plan) => (
              <option key={plan.id} value={plan.id}>
                {plan.name}
              </option>
            ))}
          </select>
        </label>
        <label className="field">
          {t("Лимит попыток входа в минуту")}
          <input
            type="number"
            min={1}
            value={settings.rateLimits.authPerMinute}
            disabled={!canEdit}
            onChange={(e) =>
              setSettings({
                ...settings,
                rateLimits: { ...settings.rateLimits, authPerMinute: Number(e.target.value) },
              })
            }
          />
        </label>
        <label className="field">
          {t("Лимит загрузок в минуту")}
          <input
            type="number"
            min={1}
            value={settings.rateLimits.uploadPerMinute}
            disabled={!canEdit}
            onChange={(e) =>
              setSettings({
                ...settings,
                rateLimits: { ...settings.rateLimits, uploadPerMinute: Number(e.target.value) },
              })
            }
          />
        </label>
      </div>
      <div className="row">
        <label className="check">
          <input
            type="checkbox"
            checked={settings.plansEnabled}
            disabled={!canEdit}
            onChange={(e) => setSettings({ ...settings, plansEnabled: e.target.checked })}
          />
          {t("Тарифы включены")}
        </label>
        <label className="check">
          <input
            type="checkbox"
            checked={settings.emailVerification}
            disabled={!canEdit}
            onChange={(e) => setSettings({ ...settings, emailVerification: e.target.checked })}
          />
          {t("Подтверждение почты")}
        </label>
        <label className="check">
          <input
            type="checkbox"
            checked={settings.maintenance}
            disabled={!canEdit}
            onChange={(e) => setSettings({ ...settings, maintenance: e.target.checked })}
          />
          {t("Режим обслуживания")}
        </label>
        <label className="check">
          <input
            type="checkbox"
            checked={settings.features.webUi}
            disabled={!canEdit || busy}
            onChange={(e) => setSettings({ ...settings, features: { ...settings.features, webUi: e.target.checked } })}
          />
          {t("Веб-кабинет (вход и регистрация на сайте)")}
        </label>
      </div>
      <div className="row">
        <p>{t("Планируемые функции аккаунтов (пока недоступны)")}</p>
        {feature("passkeyLogin", t("Вход по passkey"))}
        {feature("mobileSync", t("Мобильная синхронизация"))}
        {feature("twoFactor", t("Второй фактор"))}
      </div>
      {canEdit ? (
        <div className="row">
          <button className="primary" onClick={() => void save()} disabled={busy}>
            {busy ? t("Сохраняем…") : t("Сохранить")}
          </button>
          {saved ? <span className="muted">{t("Сохранено")}</span> : null}
        </div>
      ) : (
        <p className="muted">{t("Роль «наблюдатель»: доступен только просмотр.")}</p>
      )}
    </section>
  );
}

function PlansTab({ me, plans, onChanged }: { me: Me; plans: Plan[]; onChanged: () => Promise<void> }) {
  const [error, showError] = useError();
  const canEdit = RANK[me.role] >= RANK.admin;

  const update = async (plan: Plan, field: keyof Quotas, value: number) => {
    const next = { ...plan, quotas: { ...plan.quotas, [field]: Math.max(0, value) } };
    try {
      await api(`plans/${plan.id}`, { method: "PUT", body: JSON.stringify({ name: next.name, quotas: next.quotas }) });
      await onChanged();
    } catch (cause) {
      showError(cause);
    }
  };

  return (
    <section className="stack">
      <h2>{t("Планы и квоты (0 — без ограничения)")}</h2>
      {error ? <div className="error">{error}</div> : null}
      {plans.map((plan) => (
        <div key={plan.id} className="stack">
          <b>{plan.name}</b>
          <div className="quotas">
            {quotaFields().map(([field, label]) => (
              <label className="field" key={field}>
                {label}
                <input
                  type="number"
                  min={0}
                  defaultValue={plan.quotas[field]}
                  disabled={!canEdit}
                  onBlur={(e) => {
                    const value = Number(e.target.value);
                    if (value !== plan.quotas[field]) void update(plan, field, value);
                  }}
                />
              </label>
            ))}
          </div>
        </div>
      ))}
      {canEdit ? null : <p className="muted">{t("Изменять планы может только администратор.")}</p>}
    </section>
  );
}

export function UsersTab({ me, plans }: { me: Me; plans: Plan[] }) {
  const [users, setUsers] = useState<UserRow[]>([]);
  const [deleting, setDeleting] = useState(false);
  const [search, setSearch] = useState("");
  const [error, showError] = useError();
  const canEdit = RANK[me.role] >= RANK.admin;

  const load = useCallback(
    async (email?: string) => {
      try {
        setUsers(await api<UserRow[]>(`users${email ? `?email=${encodeURIComponent(email)}` : ""}`));
      } catch (cause) {
        showError(cause);
      }
    },
    [showError],
  );
  useEffect(() => {
    void load();
  }, [load]);

  const act = async (path: string, method: string, body?: unknown) => {
    try {
      await api(path, { method, body: body ? JSON.stringify(body) : undefined });
      await load(search || undefined);
    } catch (cause) {
      showError(cause);
    }
  };

  const remove = async (user: UserRow) => {
    if (
      deleting ||
      !window.confirm(
        t("Удалить аккаунт {0}? Баз — {1}. Все базы и их ревизии будут удалены безвозвратно.", user.id, user.vaults),
      )
    )
      return;
    setDeleting(true);
    try {
      await act(`users/${user.id}`, "DELETE");
    } finally {
      setDeleting(false);
    }
  };

  if (!canEdit) return <p className="muted">{t("Раздел доступен только администратору.")}</p>;

  return (
    <section className="stack">
      <h2>{t("Пользователи")}</h2>
      {error ? <div className="error">{error}</div> : null}
      <form
        className="row"
        onSubmit={(event) => {
          event.preventDefault();
          void load(search || undefined);
        }}
      >
        <input
          type="email"
          value={search}
          onChange={(e) => setSearch(e.target.value)}
          placeholder={t("Почта пользователя")}
        />
        <button type="submit">{t("Найти")}</button>
        <span className="muted">{t("Поиск идёт по хешу почты: сам адрес администратору не показывается.")}</span>
      </form>
      <table>
        <thead>
          <tr>
            <th>{t("Аккаунт")}</th>
            <th>{t("Статус")}</th>
            <th>{t("План")}</th>
            <th>{t("Базы")}</th>
            <th>{t("Устройства")}</th>
            <th>{t("Занято")}</th>
            <th>{t("Создан")}</th>
            <th />
          </tr>
        </thead>
        <tbody>
          {users.map((user) => (
            <tr key={user.id}>
              <td>
                <code>{user.id.slice(0, 8)}</code>
                {user.emailVerified ? null : <span className="muted"> {t("· почта не подтверждена")}</span>}
              </td>
              <td>{user.status === "blocked" ? t("заблокирован") : t("активен")}</td>
              <td>
                <select
                  value={user.plan}
                  onChange={(e) => void act(`users/${user.id}/plan`, "PUT", { plan: e.target.value })}
                >
                  {plans.map((plan) => (
                    <option key={plan.id} value={plan.id}>
                      {plan.name}
                    </option>
                  ))}
                </select>
              </td>
              <td>{user.vaults}</td>
              <td>{user.devices}</td>
              <td>{bytes(user.bytes)}</td>
              <td>{date(user.createdAt)}</td>
              <td className="actions">
                {user.status === "blocked" ? (
                  <button onClick={() => void act(`users/${user.id}/unblock`, "POST")}>{t("Разблокировать")}</button>
                ) : (
                  <button onClick={() => void act(`users/${user.id}/block`, "POST")}>{t("Заблокировать")}</button>
                )}
                <button className="danger" disabled={deleting} onClick={() => void remove(user)}>
                  {t("Удалить")}
                </button>
              </td>
            </tr>
          ))}
        </tbody>
      </table>
      {users.length === 0 ? <p className="muted">{t("Ничего не найдено.")}</p> : null}
    </section>
  );
}

function AuditTab() {
  const [rows, setRows] = useState<AuditRow[]>([]);
  const [error, showError] = useError();
  useEffect(() => {
    api<AuditRow[]>("audit").then(setRows).catch(showError);
  }, [showError]);
  if (error) return <div className="error">{error}</div>;
  return (
    <section>
      <h2>{t("Журнал действий администраторов")}</h2>
      <table>
        <thead>
          <tr>
            <th>{t("Время")}</th>
            <th>{t("Администратор")}</th>
            <th>{t("Действие")}</th>
            <th>{t("Параметры")}</th>
          </tr>
        </thead>
        <tbody>
          {rows.map((row) => (
            <tr key={row.id}>
              <td>{date(row.createdAt)}</td>
              <td>{row.admin ?? "—"}</td>
              <td>{row.action}</td>
              <td>
                <code>{JSON.stringify(row.params)}</code>
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </section>
  );
}

type Tab = "stats" | "config" | "plans" | "users" | "audit";
const tabs = (): [Tab, string][] => [
  ["stats", t("Статистика")],
  ["config", t("Конфигурация")],
  ["plans", t("Планы")],
  ["users", t("Пользователи")],
  ["audit", t("Журнал")],
];

export function App() {
  const language = useLanguage();
  useEffect(() => {
    document.title = language === "en" ? "Passmanager Sync — Admin panel" : "Passmanager Sync — админ-панель";
  }, [language]);
  const [me, setMe] = useState<Me | null>(null);
  const [plans, setPlans] = useState<Plan[]>([]);
  const [tab, setTab] = useState<Tab>("stats");
  const [loading, setLoading] = useState(true);
  const [token, setToken] = useState<string | null>(null);

  const refresh = useCallback(async () => {
    try {
      const current = await api<Me>("me");
      setMe(current);
      setPlans(await api<Plan[]>("plans"));
    } catch {
      setMe(null);
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    setToken(new URLSearchParams(window.location.search).get("token"));
    void refresh();
  }, [refresh]);

  const logout = async () => {
    await api("auth/logout", { method: "POST" }).catch(() => undefined);
    setMe(null);
  };

  if (loading) return <div className="center muted">{t("Загрузка…")}</div>;
  if (token && !me) {
    return (
      <RegisterScreen
        token={token}
        onDone={() => {
          setToken(null);
          window.history.replaceState({}, "", window.location.pathname);
        }}
      />
    );
  }
  if (!me) return <LoginScreen onDone={refresh} />;

  return (
    <div className="shell">
      <header>
        <h1>Passmanager Sync</h1>
        <LanguageSelect />
        <span className="muted">
          {me.email} · {me.role}
        </span>
        <button onClick={() => void logout()}>{t("Выйти")}</button>
      </header>
      <nav>
        {tabs().map(([id, label]) => (
          <button key={id} className={tab === id ? "active" : ""} onClick={() => setTab(id)}>
            {label}
          </button>
        ))}
      </nav>
      {tab === "stats" ? <StatsTab /> : null}
      {tab === "config" ? <ConfigTab me={me} plans={plans} /> : null}
      {tab === "plans" ? <PlansTab me={me} plans={plans} onChanged={refresh} /> : null}
      {tab === "users" ? <UsersTab me={me} plans={plans} /> : null}
      {tab === "audit" ? <AuditTab /> : null}
    </div>
  );
}
