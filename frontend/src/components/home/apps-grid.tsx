import { useEffect, useRef, useState } from "react";
import { AlertTriangle, Info, Plus, X } from "lucide-react";
import { useQuery } from "@tanstack/react-query";
import { Button } from "@/components/ui/button";
import { api, type ServiceTile } from "@/api/client";
import { useOpenChoice } from "@/components/open-prompt";
import { ServiceIcon } from "@/components/system/service-icon";
import { useAuth } from "@/hooks/use-auth";
import { openHref } from "@/lib/connect-wipe";
import { HEALTH, shellHref, toTile } from "@/lib/service-tiles";
import { cn } from "@/lib/utils";
import { Empty, Skeleton } from "./section-state";

const TIP_KEY = "styx.serviceTipDismissed";
const TIP = "Open apps with a non-admin account: proxied apps run with your Styx rights.";
const tileCls =
  "flex min-h-12 min-w-0 flex-1 items-center justify-center gap-2.5 rounded-lg border border-border px-3 py-3 text-sm " +
  "transition-colors hover:bg-accent outline-none focus-visible:ring-2 focus-visible:ring-ring";
const dockCls =
  "relative flex min-w-0 items-center gap-3 rounded-[10px] border border-transparent p-2.5 text-left " +
  "transition-colors hover:bg-accent outline-none focus-visible:ring-2 focus-visible:ring-ring";

function readDismissed(): boolean {
  try { return localStorage.getItem(TIP_KEY) === "1"; } catch { return false; }
}

function Tile({ s, focused, choose, isAdmin, onRecheck }: { s: ServiceTile; focused: boolean; choose: ReturnType<typeof useOpenChoice>; isAdmin: boolean; onRecheck: () => void }) {
  const h = HEALTH(s.up);
  const href = shellHref(s);
  // Unhealthy apps stay clickable: health is advisory, the app may still work.
  return (
    <div className={cn("-mx-2.5 flex flex-col gap-1 rounded-[10px]", !s.needs_setup && s.up === false && "bg-destructive/8")}>
      <a href={href} className={cn(dockCls, focused && "border-primary")} aria-label={s.needs_setup ? `Set up ${s.name}` : `Open ${s.name}`} aria-current={focused ? "true" : undefined} title={href}
        onClick={(e) => {
          // Native new-tab gestures and the admin setup link keep plain link behaviour.
          if (s.needs_setup || e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
          e.preventDefault();
          choose("apps", s.name, (mode) => openHref(mode, href));
        }}>
        <span className="relative">
          <ServiceIcon s={s} className="size-11 rounded-[11px]" />
          {s.needs_setup && isAdmin && (
            <span className="absolute -right-[3px] -top-[3px] size-3 rounded-full border-2 border-background bg-destructive" aria-hidden />
          )}
          {!s.needs_setup && s.up === false && (
            <span className="absolute -right-1.5 -bottom-1.5 grid size-5 place-items-center rounded-full border-2 border-background bg-destructive text-white" aria-hidden>
              <AlertTriangle className="size-2.5" strokeWidth={3} />
            </span>
          )}
          {!s.needs_setup && s.up !== false && (
            <span className={cn("absolute -bottom-0.5 -right-0.5 size-2.5 rounded-full", h.dot)} aria-hidden />
          )}
        </span>
        <span className="grid min-w-0">
          <span className="truncate">{s.name}</span>
          {!s.needs_setup && s.up === false && <span className="text-[13px] text-destructive">Unreachable</span>}
        </span>
        {s.needs_setup && isAdmin && <span className="sr-only">Needs setup</span>}
        {!s.needs_setup && s.up !== false && <span className="sr-only">{h.label}</span>}
        {s.mount_mode === "cookie-root" && <span className="sr-only">Opens full screen</span>}
      </a>
      {!s.needs_setup && s.up === false && (
        <button type="button" onClick={onRecheck} className="mb-2 ml-[66px] self-start text-[13px] underline underline-offset-3 hover:no-underline focus-visible:outline-2 focus-visible:outline-ring">Check again</button>
      )}
      {focused && (
        <Button asChild variant="outline" size="sm" className="mx-2.5 mb-2 h-auto self-start">
          <a href="/_styx/exit?next=/" aria-label={`Exit ${s.name}`}>Exit</a>
        </Button>
      )}
    </div>
  );
}

function AddAppTile({ onClick }: { onClick?: () => void }) {
  return (
    <button type="button" onClick={onClick}
      className={cn(tileCls, "justify-center border-dashed text-muted-foreground hover:text-foreground")}>
      <Plus className="size-4" aria-hidden />Add app
    </button>
  );
}

export function AppsGrid({ onOpenSettings, filter = "" }: { onOpenSettings?: () => void; filter?: string }) {
  const { user } = useAuth();
  const isAdmin = user?.role === "admin";
  const choose = useOpenChoice();
  const [tiles, setTiles] = useState<ServiceTile[] | null>(null);
  const { data: focus } = useQuery({ queryKey: ["service-focus"], queryFn: api.serviceFocus, refetchOnWindowFocus: true });
  const reload = useRef<() => void>(() => {});
  const [failed, setFailed] = useState(false);
  const [tipHidden, setTipHidden] = useState(readDismissed);

  useEffect(() => {
    let live = true;
    const load = () => api.listServiceTiles()
      .then((r) => { if (live) { setTiles(r.map(toTile).filter((x) => x.enabled)); setFailed(false); } })
      .catch(() => { if (live) { setFailed(true); setTiles((t) => t ?? []); } });
    reload.current = () => void load();
    void load();
    const t = setInterval(load, 30_000);
    return () => { live = false; clearInterval(t); };
  }, []);

  if (tiles === null) return <Skeleton rows={4} min={180} className="h-16 rounded-[10px]" />;
  if (failed && tiles.length === 0) {
    return (
      <section aria-label="Apps" className="space-y-3">
        <p className="text-sm text-muted-foreground">Couldn&apos;t load apps.</p>
        <Button variant="outline" size="sm" onClick={() => reload.current()}>Try again</Button>
      </section>
    );
  }
  if (tiles.length === 0) {
    return (
      <section aria-label="Apps" className="space-y-3">
        <Empty doc="services">{isAdmin ? "No apps yet. Add your first app." : "No apps shared with you yet."}</Empty>
        {isAdmin && <div className="flex max-w-xs"><AddAppTile onClick={onOpenSettings} /></div>}
      </section>
    );
  }

  const dismiss = () => {
    setTipHidden(true);
    try { localStorage.setItem(TIP_KEY, "1"); } catch { /* ignore */ }
  };

  return (
    <section className="space-y-3" aria-label="Apps">
      {isAdmin && !tipHidden && (
        <div className="flex items-start gap-2 rounded-md border border-border bg-muted/40 px-2.5 py-2 text-xs text-muted-foreground">
          <Info className="mt-px h-3.5 w-3.5 shrink-0 text-primary" aria-hidden />
          <p className="min-w-0 flex-1">{TIP}</p>
          <button type="button" aria-label="Dismiss tip" onClick={dismiss}
            className="-m-2 inline-flex size-11 shrink-0 items-center justify-center rounded hover:text-foreground focus-visible:outline-2 focus-visible:outline-ring">
            <X className="h-3.5 w-3.5" />
          </button>
        </div>
      )}
      <ul className="-mt-2.5 grid grid-cols-2 gap-x-8 gap-y-1 px-2.5 sm:grid-cols-[repeat(auto-fill,minmax(180px,1fr))]">
        {tiles.filter((s) => !filter || s.name.toLowerCase().includes(filter)).map((s) => <li key={s.id} className="min-w-0"><Tile s={s} focused={!!focus?.slug && focus.slug === s.slug} choose={choose} isAdmin={isAdmin} onRecheck={() => reload.current()} /></li>)}
        {isAdmin && <li className="flex items-center"><AddAppTile onClick={onOpenSettings} /></li>}
      </ul>
    </section>
  );
}
