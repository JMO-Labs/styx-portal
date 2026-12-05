import type { ReactNode } from "react";

/** A home section: name, count and note in a left column, content on the right, ruled above. */
export function HomeSection({ title, count, note, action, children, label }: {
  title: string; count?: number; note?: ReactNode; action?: ReactNode; children: ReactNode; label?: string;
}) {
  return (
    <section aria-label={label ?? title} className="grid gap-5 border-t border-border py-9 md:grid-cols-[200px_minmax(0,1fr)] md:gap-12 md:py-11">
      <div className="flex flex-wrap items-baseline gap-x-3 gap-y-2 md:block">
        <div className="flex items-baseline gap-2.5">
          <h2 className="text-[22px] leading-7 font-semibold tracking-[-0.025em]">{title}</h2>
          {count !== undefined && <span className="readout text-[13px]">{count}</span>}
        </div>
        {note && <p className="text-[13.5px] leading-snug text-muted-foreground md:mt-1.5 md:max-w-[180px]">{note}</p>}
        {action && <div className="max-md:ml-auto md:mt-4">{action}</div>}
      </div>
      <div className="min-w-0">{children}</div>
    </section>
  );
}
