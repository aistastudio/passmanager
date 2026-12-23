import { messageKey } from "../i18n";
import init, { Login } from "../generated/auth";
import { api, ApiError, overview, type SecurityAction } from "./api";

// Argon2 выполняется вне основного потока. После расшифровки названий вкладка завершает worker.
interface Credentials {
  email: string;
  password: string;
  register: boolean;
  securityAction?: SecurityAction;
}

self.onmessage = async ({ data: { email, password, register, securityAction } }: MessageEvent<Credentials>) => {
  let created = false;
  let securityDone = false;
  let securitySubmitted = false;
  let login: Login | undefined;
  try {
    await init();
    login = new Login();
    if (securityAction) {
      const { challengeId, response } = await api<{ challengeId: string; response: string }>(
        "/account/api/security/start",
        {
          request: login.start(password),
          action: securityAction,
        },
      );
      let finalization;
      try {
        finalization = login.finish(email, password, response);
      } catch {
        throw new ApiError(401, messageKey("Проверьте пароль аккаунта."));
      }
      securitySubmitted = true;
      await api("/account/api/security/finish", { challengeId, finalization });
      securityDone = true;
      if (securityAction.type === "logoutAll") {
        self.postMessage({ signedOut: true });
        return;
      }
    } else {
      if (register) {
        const { response } = await api<{ response: string }>("/v1/auth/register/start", {
          email,
          request: login.register_start(password),
        });
        const { verificationRequired } = await api<{ verificationRequired: boolean }>("/account/api/register", {
          email,
          upload: login.register_finish(email, password, response),
        });
        created = true;
        if (verificationRequired) {
          self.postMessage({ verify: true });
          return;
        }
      }
      const start = await api<{ response: string; sessionId: string }>("/v1/auth/login/start", {
        email,
        request: login.start(password),
      });
      let finalization;
      try {
        finalization = login.finish(email, password, start.response);
      } catch {
        throw new ApiError(401, messageKey("Проверьте почту и пароль аккаунта."));
      }
      await api("/account/api/login", { sessionId: start.sessionId, finalization });
    }
    const account = await overview().catch((error) => {
      if (error instanceof ApiError && error.status === 401)
        throw new ApiError(401, messageKey("Не удалось открыть сессию. Разрешите cookie для этого сайта и повторите вход."));
      throw error;
    });
    if (account.email !== email.trim().toLowerCase())
      throw new ApiError(409, messageKey("Аккаунт в другой вкладке изменился. Обновите страницу."));
    for (const device of account.devices) device.name = login.name("device", device.name) || "";
    for (const vault of account.vaults) vault.name = login.name("vault", vault.name) || "";
    self.postMessage({ account });
  } catch (e) {
    if (securityDone) {
      self.postMessage({ refresh: true });
      return;
    }
    if (securitySubmitted && !(e instanceof ApiError)) {
      self.postMessage({ error: messageKey("Не удалось получить результат операции. Обновите страницу перед повтором.") });
      return;
    }
    if (e instanceof ApiError && e.code === "verification_required") {
      self.postMessage({ verify: true });
      return;
    }
    const error = e instanceof ApiError ? e.message : messageKey("Проверьте соединение и поддержку WebAssembly.");
    self.postMessage({
      error: created ? messageKey("Аккаунт создан. Войдите с новым паролем. ") + error : error,
      login: created || (register && e instanceof ApiError && e.status === 409),
    });
  } finally {
    login?.free();
  }
};
