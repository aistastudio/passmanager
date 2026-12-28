function httpsOrigin(value: string): string | null {
  const authority = value.slice(8).split(/[/?#]/, 1)[0];
  if (
    !/^https:\/\//i.test(value) ||
    !authority ||
    authority.includes("@") ||
    /[\\\r\n\t]/.test(value) ||
    value.trim() !== value ||
    new TextEncoder().encode(value).length > 8192
  ) return null;

  try {
    const url = new URL(value);
    return url.hostname ? url.origin : null;
  } catch {
    return null;
  }
}

export function urlAliasesError(primary: string, aliases: string[]): { index: number; message: string } | null {
  if (!aliases.length) return null;
  const origins = new Set<string>();
  const primaryOrigin = httpsOrigin(primary);
  if (primaryOrigin) origins.add(primaryOrigin);
  for (const [index, raw] of aliases.entries()) {
    const url = raw.trim();
    const origin = httpsOrigin(url);
    if (!origin || origin.includes("*") || /[*\u0000-\u001f\u007f]/.test(url)) {
      return { index, message: "Введите полный HTTPS-адрес без логина, пароля и шаблонов" };
    }
    if (origins.has(origin)) return { index, message: "Каждый сайт должен иметь свой домен или порт" };
    origins.add(origin);
  }
  return null;
}
