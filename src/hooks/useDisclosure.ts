import { createContext, useContext, useEffect, useState } from "react";

// Замена содержимого KDBX может изменить значение уже раскрытого поля.
export const SecretsPaused = createContext(false);

export function useDisclosure() {
  const paused = useContext(SecretsPaused);
  const [revealed, setRevealed] = useState(false);
  useEffect(() => {
    if (!revealed) return;
    if (paused) {
      setRevealed(false);
      return;
    }
    const hide = () => setRevealed(false);
    window.addEventListener("blur", hide);
    document.addEventListener("visibilitychange", hide);
    return () => {
      window.removeEventListener("blur", hide);
      document.removeEventListener("visibilitychange", hide);
    };
  }, [revealed, paused]);
  return [!paused && revealed, setRevealed] as const;
}
