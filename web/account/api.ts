export interface Overview {
  email: string;
  expiresIn: number;
  maxDevices: number;
  maxVaults: number;
  devices: { name: string; platform: string; seen: string }[];
  vaults: { name: string; size: number; updated: string; revision: number }[];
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
      data?.error?.message || "Сервер не ответил. Повторите попытку.",
      data?.error?.code,
    );
  }
  return response.status === 204 ? (undefined as T) : response.json();
}

export const overview = () => api<Overview>("/account/api/overview");

export async function registrationOpen() {
  try {
    const config = await api<{ registration: string; maintenance: boolean; features: { webUi: boolean } }>(
      "/v1/config",
    );
    return config.registration === "open" && config.features.webUi && !config.maintenance;
  } catch {
    // При сбое запроса настроек окончательное решение остаётся за сервером.
    return true;
  }
}
