import { useCallback, useEffect, useRef, useState } from "react";
import { Monitor, X } from "lucide-react";
import { browserAccess, browserText as t, type BrowserRequest, type BrowserStatus } from "../lib/browser";
import type { VaultInfo } from "../lib/types";
import { SetupInstructions } from "./SetupInstructions";
import { Button } from "./ui/Button";
import { Dialog } from "./ui/Dialog";
import { Field, Input } from "./ui/Input";

function useBrowserStatus() {
  const [status, setStatus] = useState<BrowserStatus | null>(null);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const updating = useRef(false);
  const statusRead = useRef(0);

  useEffect(() => {
    let active = true;
    let unsubscribe: (() => void) | undefined;
    function refresh() {
      if (updating.current) return;
      const version = ++statusRead.current;
      const current = () => active && version === statusRead.current;
      void browserAccess.status().then((next) => {
        if (current()) {
          setStatus(next);
          setError("");
        }
      }, () => {
        if (current()) setError(t("Не удалось загрузить настройки доступа из браузера."));
      });
    }
    refresh();
    void browserAccess.onChange(refresh).then((stop) => {
      if (active) unsubscribe = stop;
      else stop();
    }).catch(() => undefined);
    return () => {
      active = false;
      unsubscribe?.();
    };
  }, []);

  async function update(change: () => Promise<BrowserStatus>) {
    if (updating.current) return;
    updating.current = true;
    statusRead.current++;
    setBusy(true);
    setError("");
    try {
      setStatus(await change());
    } catch {
      setError(t("Не удалось изменить доступ из браузера."));
      await browserAccess.status().then(setStatus, () => undefined);
    } finally {
      updating.current = false;
      setBusy(false);
    }
  }

  return { status, error, busy, update };
}

export function BrowserPreferences() {
  const { status, error, busy, update } = useBrowserStatus();
  return (
    <section className="space-y-2 border-t border-border pt-4" aria-labelledby="browser-access-heading">
      <h3 id="browser-access-heading" className="font-medium">{t("Доступ из браузера")}</h3>
      <p className="text-xs text-muted-foreground">
        {t("Локальная связь с расширением Passmanager для Chrome, Edge и Brave. Связанное расширение видит названия баз и состояние блокировки.")}
      </p>
      {status ? (
        <>
          <details className="text-xs">
            <summary className="cursor-pointer font-medium">{t("Как подключить расширение")}</summary>
            <SetupInstructions inSettings />
          </details>
          <p aria-live="polite" className="text-xs text-muted-foreground">{t("Связанных сеансов браузера: {0}", status.paired)}</p>
          {status.storageUnavailable && <p role="alert" className="text-xs text-destructive">
            {t("Хранилище ключей недоступно. При повторном подключении система может запросить доступ к сохранённым связям.")}
          </p>}
          {status.enabled && status.devices?.map(device => (
            <div key={device.id} className="space-y-2 border-t border-border py-2">
              <div className="flex items-center justify-between gap-2">
                <div className="min-w-0 text-sm">
                  <strong>{device.client || "Chromium"} · {device.id.slice(0, 6)}</strong>
                  <p className="text-xs text-muted-foreground">{device.persistent ? t("Постоянная связь") : t("До перезапуска")}</p>
                  {device.lastUsed > 0 && <p className="text-xs text-muted-foreground">{t("Последний запрос")} · {new Date(device.lastUsed).toLocaleString(document.documentElement.lang || undefined)}</p>}
                </div>
                <Button size="sm" variant="ghost" disabled={busy} onClick={() => void update(() => browserAccess.revokeDevice(device.id))}>
                  {t("Отключить браузер")}
                </Button>
              </div>
              {status.grants?.filter(grant => grant.deviceId === device.id).map(grant => (
                <div key={grant.id} className="flex items-center justify-between gap-2 text-xs">
                  <div className="min-w-0 break-all">
                    <bdi dir="ltr" className="font-mono">{grant.origin}</bdi>
                    <p><bdi>{[grant.title, grant.username].filter(Boolean).join(" · ")}</bdi></p>
                    <p className="text-muted-foreground"><bdi>{grant.vault}</bdi> · {grant.action === "entries" ? t("Список записей") : grant.action === "totp" ? "TOTP" : grant.part === "username" ? t("Заполнить только логин") : grant.part === "password" ? t("Заполнить только пароль") : t("Логин и пароль")}</p>
                  </div>
                  <Button size="sm" variant="ghost" disabled={busy} onClick={() => void update(() => browserAccess.revokeGrant(grant.id))}>
                    {t("Отозвать")}
                  </Button>
                </div>
              ))}
            </div>
          ))}
          {!status.enabled && status.repair && (
            <p role="alert" className="text-xs text-muted-foreground">
              {t("Браузер не подключён к этой копии Passmanager. Если вы переместили или переустановили приложение, восстановите доступ и проверьте связь в расширении.")}
            </p>
          )}
          {!status.enabled && !status.repair && status.cleanup && (
            <p role="alert" className="text-xs text-destructive">
              {t("Доступ из браузера выключен. Требуется завершить удаление настроек связи.")}
            </p>
          )}
          <div className="flex flex-wrap gap-2">
            <Button size="sm" disabled={busy} onClick={() => void update(() => browserAccess.enable(!status.enabled))}>
              {status.enabled ? t("Отключить доступ") : status.repair ? t("Восстановить доступ") : t("Включить доступ")}
            </Button>
            {status.enabled && status.storageUnavailable && (
              <Button size="sm" variant="ghost" disabled={busy} onClick={() => void update(browserAccess.retryPairings)}>
                {t("Повторить подключение")}
              </Button>
            )}
            {status.enabled && (
              <Button size="sm" variant="ghost" disabled={busy} onClick={() => void update(browserAccess.revoke)}>
                {t("Отозвать все связи")}
              </Button>
            )}
            {!status.enabled && (status.cleanup || status.repair) && (
              <Button size="sm" variant="ghost" disabled={busy} onClick={() => void update(() => browserAccess.enable(false))}>
                {status.repair ? t("Удалить настройки связи") : t("Повторить удаление")}
              </Button>
            )}
          </div>
        </>
      ) : !error && <p role="status" className="text-xs text-muted-foreground">{t("Загружаем настройки доступа…")}</p>}
      {error && <p role="alert" className="text-xs text-destructive">{error}</p>}
    </section>
  );
}

export function BrowserSetup({ onFinish }: { onFinish: () => void }) {
  const { status, error, busy, update } = useBrowserStatus();
  const enabled = status?.enabled;
  const paired = enabled && status.paired > 0;
  return (
    <section aria-labelledby="setup-title" className="max-h-[34vh] overflow-y-auto border-b border-border bg-muted/40 px-6 py-3">
      <div className="mx-auto flex max-w-5xl items-start justify-between gap-5">
        <div className="min-w-0 space-y-1">
          <h2 id="setup-title" className="text-sm font-semibold">
            {paired ? t("3 из 3 · Проверьте автозаполнение") : t("2 из 3 · Подключите браузер по желанию")}
          </h2>
          {!status && !error && <p role="status" className="text-xs">{t("Загружаем настройки доступа…")}</p>}
          {status && !enabled && <p className="text-xs text-muted-foreground">
            {status.repair ? t("Браузер не подключён к этой копии Passmanager. Если вы переместили или переустановили приложение, восстановите доступ и проверьте связь в расширении.") :
              t("Локальная связь с расширением Passmanager для Chrome, Edge и Brave. Связанное расширение видит названия баз и состояние блокировки.")}
          </p>}
          {status?.storageUnavailable && <p role="alert" className="text-xs text-destructive">
            {t("Хранилище ключей недоступно. При повторном подключении система может запросить доступ к сохранённым связям.")}
          </p>}
          {enabled && (paired ? <p role="status" className="text-xs text-muted-foreground">
            {t("В расширении нажмите «Проверить связь», затем «Проверить автозаполнение». Для теста используются вымышленные данные.")}
          </p> : <SetupInstructions />)}
          {error && <p role="alert" className="text-xs text-destructive">{error}</p>}
        </div>
        <div className="flex shrink-0 items-center gap-2">
          {enabled && status.storageUnavailable && <Button size="sm" disabled={busy} onClick={() => void update(browserAccess.retryPairings)}>
            {t("Повторить подключение")}
          </Button>}
          {status && !enabled && <Button size="sm" variant="primary" disabled={busy} onClick={() => void update(() => browserAccess.enable(true))}>
            {status.repair ? t("Восстановить доступ") : t("Включить доступ")}
          </Button>}
          <Button size="sm" disabled={busy} variant={paired ? "primary" : "ghost"} onClick={onFinish}>
            {paired ? t("Готово") : enabled ? t("Скрыть подсказку") : t("Пропустить")}
          </Button>
        </div>
      </div>
    </section>
  );
}

type Inbox = { request: BrowserRequest; expires: number; vaults: VaultInfo[] };

export function useBrowserRequest(vaults: VaultInfo[], blocked: boolean, sessionActive: () => boolean) {
  const [inbox, setInbox] = useState<Inbox | null>(null);
  const [review, setReview] = useState<{ id: string; vaults: VaultInfo[] } | null>(null);
  const [error, setError] = useState<"pair" | "request" | null>(null);
  const [responding, setResponding] = useState(false);
  const response = useRef(false);
  const retiredRequest = useRef<string | null>(null);
  const sequence = useRef(0);
  const refresh = useCallback(async () => {
    if (!browserAccess.available()) return;
    const read = ++sequence.current;
    try {
      const request = await browserAccess.pending();
      if (read !== sequence.current) return;
      if (!request || request.id === retiredRequest.current || request.secondsLeft <= 0) {
        setInbox(null);
        return;
      }
      const expires = Date.now() + request.secondsLeft * 1000;
      setInbox((previous) => ({
        request,
        expires: previous?.request.id === request.id ? Math.min(previous.expires, expires) : expires,
        vaults,
      }));
    } catch {
      if (read === sequence.current) setInbox(null);
    }
  }, [vaults]);
  const refreshRef = useRef(refresh);
  refreshRef.current = refresh;

  useEffect(() => {
    void refresh();
    return () => { sequence.current++; };
  }, [refresh]);

  useEffect(() => {
    if (!browserAccess.available()) return;
    let active = true;
    let unsubscribe: (() => void) | undefined;
    const changed = () => { if (active) void refreshRef.current(); };
    void browserAccess.onChange(changed).then((stop) => {
      if (!active) {
        stop();
        return;
      }
      unsubscribe = stop;
      changed();
    }).catch(() => undefined);
    window.addEventListener("focus", changed);
    return () => {
      active = false;
      unsubscribe?.();
      window.removeEventListener("focus", changed);
    };
  }, []);

  const requestId = inbox?.request.id;
  const expires = inbox?.expires;
  useEffect(() => {
    if (!requestId || expires === undefined) return;
    const timer = window.setTimeout(() => {
      retiredRequest.current = requestId;
      setInbox((current) => current?.request.id === requestId ? null : current);
      setReview((current) => current?.id === requestId ? null : current);
      void refreshRef.current();
    }, Math.max(0, expires - Date.now()));
    return () => window.clearTimeout(timer);
  }, [requestId, expires]);

  const request = inbox?.request ?? null;
  const targetVault = vaults.find((vault) => vault.id === request?.vaultId);
  const needsUnlock = request?.vaultId ? !targetVault || targetVault.locked : !vaults.some((vault) => !vault.locked);
  const loadingChoices = request?.action !== "pair" && inbox?.vaults !== vaults;
  const canReview = !!request && !blocked && (
    request.action === "pair" || (!needsUnlock && !loadingChoices && (request.action === "create" ? !!targetVault : request.action === "entries" || request.choices.length > 0))
  );
  const reviewing = canReview && review?.id === request?.id && (request?.action === "pair" || review?.vaults === vaults);
  useEffect(() => {
    if (!reviewing) setReview(null);
  }, [reviewing]);

  const presented = useRef<string | null>(null);
  useEffect(() => {
    if (!canReview || !request || request.action === "pair" || presented.current === request.id) return;
    presented.current = request.id;
    setError(null);
    setReview({ id: request.id, vaults });
  }, [canReview, request, vaults]);

  async function respond(choice: string | null, code: string | null, remember = false) {
    if (!inbox || response.current || blocked || !sessionActive() || Date.now() >= inbox.expires) return;
    if ((choice !== null || code !== null) && !reviewing) return;
    const { id } = inbox.request;
    response.current = true;
    setResponding(true);
    setError(null);
    try {
      await browserAccess.respond(id, choice, code, remember);
    } catch {
      if (sessionActive()) setError(code !== null ? "pair" : "request");
    } finally {
      response.current = false;
      if (sessionActive()) {
        retiredRequest.current = id;
        setResponding(false);
        setReview((current) => current?.id === id ? null : current);
        setInbox((current) => current?.request.id === id ? null : current);
        void refreshRef.current();
      }
    }
  }

  return {
    request, targetVault, needsUnlock, loadingChoices, blocked, canReview, reviewing, responding, error, respond,
    openReview: () => {
      if (!canReview || !request) return;
      setError(null);
      setReview({ id: request.id, vaults });
    },
    closeReview: () => setReview(null),
    dismissError: () => setError(null),
  };
}

type RequestState = ReturnType<typeof useBrowserRequest>;

function requestTitle(request: BrowserRequest) {
  if (request.action === "pair") return t("Связать расширение Passmanager");
  if (request.action === "entries") return t("Показать записи в расширении");
  if (request.action === "create") return t("Добавить запись для сайта");
  if (request.part === "username") return t("Заполнить только логин");
  if (request.part === "password") return t("Заполнить только пароль");
  return request.action === "totp" ? t("Заполнить одноразовый код (TOTP)") : t("Заполнить логин и пароль");
}

export function BrowserRequestBanner({ state }: { state: RequestState }) {
  const { request, error } = state;
  return (
    <>
      {request && (
        <div className="flex shrink-0 flex-wrap items-center gap-x-3 gap-y-2 border-b border-border bg-muted/50 px-4 py-2 text-sm">
          <Monitor aria-hidden="true" className="size-4 shrink-0 text-muted-foreground" />
          <div className="min-w-0 flex-1" role="status">
            <p className="font-medium">{requestTitle(request)}</p>
            {request.origin && <bdi dir="ltr" className="font-mono break-all text-xs">{request.origin}</bdi>}
            {request.action !== "pair" && (
              state.needsUnlock ? <p className="text-xs text-muted-foreground">{state.targetVault
                ? t("Разблокируйте базу «{0}», чтобы продолжить.", state.targetVault.name)
                : t("Разблокируйте базу, чтобы продолжить.")}</p>
                : request.action !== "create" && !state.loadingChoices && request.choices.length === 0 && (
                  <p className="text-xs text-muted-foreground">{state.targetVault
                    ? t("В выбранной базе нет подходящих записей. Отклоните запрос и смените базу в расширении.")
                    : t("В открытых базах нет подходящих записей.")}</p>
                )
            )}
          </div>
          {!state.blocked && (
            <div className="flex shrink-0 items-center gap-2">
              <Button size="sm" variant="ghost" disabled={state.responding} onClick={() => void state.respond(null, null)}>
                {t("Отклонить")}
              </Button>
              {state.canReview && (
                <Button size="sm" disabled={state.responding} onClick={state.openReview}>{t("Просмотреть запрос")}</Button>
              )}
            </div>
          )}
        </div>
      )}
      {error && (
        <div className="flex shrink-0 items-center gap-3 border-b border-border bg-muted/50 px-4 py-2">
          <p role="alert" className="flex-1 text-sm text-destructive">
            {error === "pair" ? t("Код не совпал или срок запроса истёк. Начните связывание заново в расширении.")
              : t("Не удалось обработать запрос. Повторите действие в расширении.")}
          </p>
          <Button size="icon" variant="ghost" onClick={state.dismissError} aria-label={t("Скрыть сообщение")}>
            <X className="size-4" aria-hidden="true" />
          </Button>
        </div>
      )}
    </>
  );
}

export function BrowserRequestDialog({ state, onCreate }: {
  state: RequestState;
  onCreate: (id: string, vault: string, origin: string) => void;
}) {
  const [code, setCode] = useState("");
  const [remember, setRemember] = useState(false);
  const [shared, setShared] = useState<string[]>([]);
  const [selected, setSelected] = useState<string | null>(() => {
    const target = state.request;
    return target && (target.action === "login" || target.action === "totp") &&
      target.targeted && target.choices.length === 1 ? target.choices[0].id : null;
  });
  const request = state.request;
  if (!request || !state.reviewing) return null;
  const pair = request.action === "pair";
  const listing = request.action === "entries";
  const creating = request.action === "create";
  const noMatches = listing && request.choices.length === 0;
  const validCode = /^[a-f0-9]{6}$/i.test(code);
  const validChoice = request.choices.some((choice) => choice.id === selected);
  const approved = pair ? validCode : creating ? !!request.vaultId : listing
    ? noMatches || (shared.length > 0 && shared.every(id => request.choices.some(c => c.id === id))) : validChoice;
  return (
    <Dialog
      open
      title={requestTitle(request)}
      onClose={state.closeReview}
      busy={state.responding}
      footer={(
        <>
          <Button size="sm" variant="ghost" disabled={state.responding} onClick={() => void state.respond(null, null)}>
            {t("Отклонить")}
          </Button>
          <Button
            size="sm"
            variant="primary"
            type="submit"
            form="browser-request-form"
            disabled={!approved || state.responding}
          >
            {pair ? t("Подтвердить связь") : creating ? t("Открыть редактор") : noMatches ? t("Сообщить расширению") : listing ? t("Разрешить показ") : t("Разрешить заполнение")}
          </Button>
        </>
      )}
    >
      <form className="space-y-3" id="browser-request-form" onSubmit={(event) => {
        event.preventDefault();
        if (!approved) return;
        if (creating && request.vaultId) onCreate(request.id, request.vaultId, request.origin);
        else if (listing) void state.respond(JSON.stringify(noMatches ? [] : shared), null);
        else void state.respond(pair ? null : selected, pair ? code.toLowerCase() : null, remember);
      }}>
        {pair ? (
          <>
            <p className="text-sm text-muted-foreground">{t("Введите код из шести символов, который показан в открытом вами расширении Passmanager.")}</p>
            <Field label={t("Код связывания")} htmlFor="browser-pairing-code">
              <Input
                id="browser-pairing-code"
                autoComplete="off"
                spellCheck={false}
                maxLength={6}
                className="font-mono"
                value={code}
                onChange={(event) => setCode(event.target.value)}
                disabled={state.responding}
                data-autofocus
              />
            </Field>
            {request.client && (
              <label className="flex items-start gap-3 text-sm">
                <input type="checkbox" className="mt-1" checked={remember} disabled={state.responding}
                  onChange={event => setRemember(event.target.checked)} />
                <span>{t("Сохранить связь с {0} после перезапуска", request.client)}
                  <span className="block text-xs text-muted-foreground">{t("Разрешения на заполнение и показ записей сбрасываются при блокировке.")}</span>
                </span>
              </label>
            )}
          </>
        ) : (
          <>
            <bdi dir="ltr" className="block font-mono break-all text-sm">{request.origin}</bdi>
            {creating ? (
              <div className="space-y-2 text-sm">
                <p>{t("База «{0}»", state.targetVault?.name ?? "")}</p>
                <p>{request.fillAfterCreate
                  ? t("После создания логин и пароль будут переданы этой странице. Отмена или смена вкладки прервёт заполнение.")
                  : t("Выберите группу и создайте запись. Данные не будут отправлены на страницу.")}</p>
              </div>
            ) : noMatches ? (
              <p className="text-sm">{t("Для этого сайта нет подходящих записей в выбранных открытых базах. Сообщить об этом расширению?")}</p>
            ) : <>
            <p className="text-sm text-muted-foreground">{listing
              ? t("До блокировки расширение увидит названия, логины и наличие TOTP. Для этого сайта можно запомнить выбор аккаунта. Заполнение требует отдельного разрешения.")
              : t("Выберите запись для этого сайта.")}</p>
            <fieldset disabled={state.responding} className="space-y-2">
              <legend className="sr-only">{t("Запись")}</legend>
              {request.choices.map(({ id, title, username, vault, path, group }) => (
                <label key={id} className="flex items-start gap-3 rounded-md border border-border p-3 text-sm">
                  {listing ? (
                    <input type="checkbox" className="mt-1" checked={shared.includes(id)}
                      disabled={shared.length >= 100 && !shared.includes(id)}
                      onChange={() => setShared(ids => ids.includes(id) ? ids.filter(item => item !== id) : [...ids, id])} />
                  ) : <input type="radio" name="browser-entry" className="mt-1" checked={id === selected} onChange={() => setSelected(id)} />}
                  <div className="min-w-0 break-words">
                    <bdi className="block font-medium">{title || t("Без названия")}</bdi>
                    {username && <bdi className="block">{username}</bdi>}
                    <div className="text-xs text-muted-foreground">
                      <bdi>{vault}</bdi>{group && <> · <bdi>{group}</bdi></>}
                      {path && <bdi className="block">{path}</bdi>}
                    </div>
                  </div>
                </label>
              ))}
            </fieldset>
            {!listing && <label className="flex items-start gap-3 text-sm">
              <input type="checkbox" className="mt-1" checked={remember} disabled={state.responding}
                onChange={(event) => setRemember(event.target.checked)} />
              <span>
                {t("Не спрашивать снова до блокировки")}
                <span className="block text-xs text-muted-foreground">
                  {t("Только для этой записи, сайта и действия. Расширение не сохраняет пароли и коды.")}
                </span>
              </span>
            </label>}
            </>}
          </>
        )}
      </form>
    </Dialog>
  );
}
