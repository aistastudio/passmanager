import { cn } from "../../lib/cn";

/** Заглушка, повторяющая форму содержимого, чтобы вёрстка не прыгала при загрузке. */
export function Skeleton({ className }: { className?: string }) {
  return <div className={cn("animate-pulse rounded-md bg-muted", className)} aria-hidden="true" />;
}
