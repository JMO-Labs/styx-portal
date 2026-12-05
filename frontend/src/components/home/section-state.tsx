import type { CSSProperties, ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { DOCS } from "@/lib/utils";

/** Placeholder rows while a section's first fetch is in flight, so "nothing here" never shows early. */
export function Skeleton({ rows = 3, className = "h-[62px] rounded-xl", min = 300 }: { rows?: number; className?: string; /** card min width; 0 = full-width rows */ min?: number }) {
  return (
    <div role="status" aria-label="Loading" className="grid gap-2.5 sm:[grid-template-columns:var(--cols)]" style={{ "--cols": min ? `repeat(auto-fill,minmax(${min}px,1fr))` : "1fr" } as CSSProperties}>
      {Array.from({ length: rows }, (_, i) => <div key={i} className={`animate-pulse bg-secondary ${className}`} />)}
    </div>
  );
}

/** A failed first load: say so and offer a retry instead of an empty-state lie. */
export function LoadFailed({ what, onRetry }: { what: string; onRetry: () => void }) {
  return (
    <div className="flex flex-wrap items-center gap-3 text-sm text-muted-foreground">
      <span>Couldn&apos;t load {what}.</span>
      <Button variant="outline" size="sm" onClick={onRetry}>Try again</Button>
    </div>
  );
}

/** Empty section: what this is, one next step, and where to read more. */
export function Empty({ children, doc }: { children: ReactNode; doc?: string }) {
  return (
    <div className="flex max-w-[75ch] flex-wrap items-baseline gap-x-2 gap-y-1 text-sm text-muted-foreground">
      <p>{children}</p>
      {doc && <a href={`${DOCS}/${doc}/`} target="_blank" rel="noreferrer" className="text-primary underline underline-offset-4 hover:no-underline">How this works</a>}
    </div>
  );
}
