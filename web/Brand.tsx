import { KeyRound } from "lucide-react";
import "@fontsource-variable/inter";
import "./style.css";

export function Brand() {
  return (
    <a className="brand" href="/" aria-label="Passmanager, главная">
      <span>
        <KeyRound aria-hidden size={21} />
      </span>
      Passmanager
    </a>
  );
}
