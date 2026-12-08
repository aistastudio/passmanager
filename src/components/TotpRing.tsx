import { cn } from "../lib/cn";

/** Кольцо обратного отсчёта: показывает, сколько секунд осталось жить коду. */
export function TotpRing({ remaining, period }: { remaining: number; period: number }) {
  const size = 18;
  const stroke = 2.5;
  const radius = (size - stroke) / 2;
  const circumference = 2 * Math.PI * radius;
  const progress = period > 0 ? Math.max(0, Math.min(1, remaining / period)) : 0;

  return (
    <svg width={size} height={size} viewBox={`0 0 ${size} ${size}`} className="-rotate-90" aria-hidden="true">
      <circle cx={size / 2} cy={size / 2} r={radius} fill="none" strokeWidth={stroke} className="stroke-muted" />
      <circle
        cx={size / 2}
        cy={size / 2}
        r={radius}
        fill="none"
        strokeWidth={stroke}
        strokeLinecap="round"
        strokeDasharray={circumference}
        strokeDashoffset={circumference * (1 - progress)}
        // Кольцо отображает оставшееся время, поэтому движение линейное.
        className={cn(
          "stroke-primary motion-safe:transition-[stroke-dashoffset] motion-safe:duration-1000 motion-safe:ease-linear",
          remaining <= 5 && "stroke-warning",
        )}
      />
    </svg>
  );
}
