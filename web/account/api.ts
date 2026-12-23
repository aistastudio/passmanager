import { messageKey } from "../i18n";
export interface Overview {
  email: string;
  expiresIn: number;
  maxDevices: number;
  maxVaults: number;
  devices: { id: string; name: string; platform: string; seen: string }[];
  vaults: { name: string; size: number; updated: string; revision: number }[];
  logins: { type: "app" | "web"; date: string }[];
}

export class ApiError extends Error {
  constructor(
    public status: number,
    message: string,
    public code?: string,
  ) {
    super(message);
  }
}

export async function api<T = void>(url: string, body?: object): Promise<T> {
  const response = await fetch(url, {
    method: body ? "POST" : "GET",
    headers: { "X-Passmanager-Web": "1", ...(body ? { "Content-Type": "application/json" } : {}) },
    body: body ? JSON.stringify(body) : undefined,
    mode: "same-origin",
    redirect: "error",
    cache: "no-store",
    signal: AbortSignal.timeout(20000),
  });
  if (!response.ok) {
    const data = await response.json().catch(() => null);
    throw new ApiError(
      response.status,
      data?.error?.message || messageKey("Сервер не ответил. Повторите попытку."),
      data?.error?.code,
    );
  }
  return response.status === 204 ? (undefined as T) : response.json();
}

export const overview = () => api<Overview>("/account/api/overview");

export type SecurityAction = { type: "revokeDevice"; id: string } | { type: "revokeDevices" } | { type: "logoutAll" };

export type AccountAvailability = "open" | "closed" | "disabled" | "maintenance" | "unavailable";

export async function accountAvailability(): Promise<AccountAvailability> {
  try {
    const config = await api<{ registration: string; maintenance: boolean; features: { webUi: boolean } }>(
      "/v1/config",
    );
    if (config.maintenance) return "maintenance";
    if (!config.features.webUi) return "disabled";
    return config.registration === "open" ? "open" : "closed";
  } catch {
    return "unavailable";
  }
}
