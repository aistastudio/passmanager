/** В релизе адрес облака задаётся при сборке, при разработке используется локальный стенд. */
export function releaseCloudUrl(configured?: string): string | null {
  const raw = configured?.trim();
  if (!raw) return null;
  try {
    const url = new URL(raw);
    if (url.protocol !== "https:") return null;
    if (url.username || url.password || url.search || url.hash) return null;
    return url.href.replace(/\/+$/, "");
  } catch {
    return null;
  }
}

export const PASSMANAGER_CLOUD_URL =
  import.meta.env.DEV || import.meta.env.MODE === "local-cloud"
    ? "http://localhost:18789"
    : releaseCloudUrl(import.meta.env.VITE_PASSMANAGER_CLOUD_URL);
