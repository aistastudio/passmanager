import { t } from "../i18n";

export function isWindows() {
  return typeof navigator !== "undefined" && /^Win/i.test(navigator.platform || navigator.userAgent);
}

export function biometricLabel(message: Parameters<typeof t>[0], ...args: (string | number)[]) {
  // Translate the template first, without changing user-supplied names.
  const text = t(message);
  const label = isWindows() ? text.replace(/Touch ID/g, "Windows Hello") : text;
  return label.replace(/\{(\d+)\}/g, (_, i) => String(args[Number(i)]));
}
