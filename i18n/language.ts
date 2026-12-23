export type Language = "ru" | "en";
export const languageKey = "passmanager-language";

function savedLanguage(): Language {
  try {
    return localStorage.getItem(languageKey) === "en" ? "en" : "ru";
  } catch {
    return "ru";
  }
}

let language = savedLanguage();
const listeners = new Set<() => void>();

function changeLanguage(next: Language) {
  if (language === next) return;
  language = next;
  listeners.forEach((listener) => listener());
}

function onStorage(event: StorageEvent) {
  if (event.key === languageKey || event.key === null) changeLanguage(savedLanguage());
}

function onPageShow(event: PageTransitionEvent) {
  if (event.persisted) changeLanguage(savedLanguage());
}

export function subscribe(listener: () => void) {
  listeners.add(listener);
  if (listeners.size === 1) {
    window.addEventListener("storage", onStorage);
    window.addEventListener("pageshow", onPageShow);
  }
  return () => {
    listeners.delete(listener);
    if (listeners.size === 0) {
      window.removeEventListener("storage", onStorage);
      window.removeEventListener("pageshow", onPageShow);
    }
  };
}

export function getLanguage() {
  return language;
}

export function locale() {
  return language === "en" ? "en-US" : "ru-RU";
}

export function setLanguage(next: Language) {
  try {
    localStorage.setItem(languageKey, next);
  } catch {
    // The selection still works for the lifetime of this window.
  }
  changeLanguage(next);
}

export function translator<Messages extends Record<string, string>>(en: Messages) {
  return (key: keyof Messages & string, ...args: (string | number)[]): string => {
    const template = language === "en" ? en[key] : key;
    return args.length ? template.replace(/\{(\d+)\}/g, (_, i) => String(args[Number(i)])) : template;
  };
}
