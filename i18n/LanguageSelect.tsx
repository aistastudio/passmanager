import { useLayoutEffect, useSyncExternalStore } from "react";
import { getLanguage, setLanguage, subscribe } from "./language";
import "./language.css";

export function useLanguage() {
  const language = useSyncExternalStore(subscribe, getLanguage);
  useLayoutEffect(() => {
    document.documentElement.lang = language;
  }, [language]);
  return language;
}

export function LanguageSelect() {
  const label = getLanguage() === "en" ? "Language" : "Язык";
  return (
    <select
      className="language-select"
      aria-label={label}
      title={label}
      value={getLanguage()}
      onChange={(event) => setLanguage(event.target.value === "en" ? "en" : "ru")}
    >
      <option lang="ru" value="ru" aria-label="Русский">RU</option>
      <option lang="en" value="en" aria-label="English">EN</option>
    </select>
  );
}
