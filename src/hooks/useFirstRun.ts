import { useState } from "react";
import { browserAccess } from "../lib/browser";

const key = "passmanager.firstRun.v1";
type Step = "vault" | "browser" | "done";

function initialStep(): Step {
  if (!browserAccess.available()) return "done";
  try {
    const saved = localStorage.getItem(key);
    if (saved === "browser" || saved === "done") return saved;
  } catch {
    // The guide can still run for the duration of this window.
  }
  return "vault";
}

export function useFirstRun() {
  const [step, setStep] = useState(initialStep);
  function advance(next: Exclude<Step, "vault">) {
    setStep(next);
    try {
      localStorage.setItem(key, next);
    } catch {
      // No vault identifiers or authentication state are needed for setup.
    }
  }
  return { step, advance };
}
