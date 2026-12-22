import init, { Login } from "../generated/auth";
import { api, ApiError, overview } from "./api";

// Argon2 выполняется вне основного потока. После расшифровки названий вкладка завершает worker.
self.onmessage = async ({ data: { email, password } }: MessageEvent<{ email: string; password: string }>) => {
  let login: Login | undefined;
  try {
    await init();
    login = new Login();
    const start = await api<{ response: string; sessionId: string }>("/v1/auth/login/start", {
      email,
      request: login.start(password),
    });
    let finalization;
    try {
      finalization = login.finish(email, password, start.response);
    } catch {
      throw new ApiError(401, "Проверьте почту и пароль аккаунта.");
    }
    await api("/account/api/login", { sessionId: start.sessionId, finalization });
    const account = await overview().catch((error) => {
      if (error instanceof ApiError && error.status === 401)
        throw new ApiError(401, "Не удалось открыть сессию. Разрешите cookie для этого сайта и повторите вход.");
      throw error;
    });
    if (account.email !== email.trim().toLowerCase())
      throw new ApiError(409, "Аккаунт в другой вкладке изменился. Обновите страницу.");
    for (const device of account.devices) device.name = login.name("device", device.name) || "";
    for (const vault of account.vaults) vault.name = login.name("vault", vault.name) || "";
    self.postMessage({ account });
  } catch (e) {
    self.postMessage({
      error:
        e instanceof ApiError ? e.message : "Не удалось выполнить вход. Проверьте соединение и поддержку WebAssembly.",
    });
  } finally {
    login?.free();
  }
};
