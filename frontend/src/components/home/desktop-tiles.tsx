import type { Workstation } from "@/api/client";
import { Button } from "@/components/ui/button";
import { cn, timeAgo } from "@/lib/utils";
import { WorkstationIcon } from "@/components/system/workstation-icon";
import { UsageLine } from "@/components/system/usage-meters";
import { RowMenu } from "./row-menu";

export function wsStatus(ws: Workstation): string {
  if (ws.status !== "online") return "Offline";
  if (ws.in_use_self) return "Connected";
  if (ws.in_use) return `In use by ${ws.in_use_by ?? "someone"}`;
  return "Online";
}

interface Props {
  workstations: Workstation[];
  onConnect: (ws: Workstation) => void;
  onDetails: (ws: Workstation) => void;
}

const DOT: Record<string, string> = { Offline: "bg-muted-foreground/40", Online: "bg-success", Connected: "bg-primary" };

/** Right-column readout: GPU when online, last heartbeat when not. */
function fact(ws: Workstation): string {
  if (ws.status !== "online") return ws.last_heartbeat ? `seen ${timeAgo(ws.last_heartbeat)}` : "never seen";
  const gpu = (ws.gpu_info ?? {}) as Record<string, string | undefined>;
  return String(gpu.model || gpu.vendor || ws.display_server || "");
}

export function DesktopTiles({ workstations, onConnect, onDetails }: Props) {
  return (
    <ul className="-mt-3">
      {workstations.map((ws) => {
        const online = ws.status === "online";
        const status = wsStatus(ws);
        return (
          <li key={ws.id} className="grid min-h-[52px] grid-cols-[minmax(0,1fr)_auto_auto] items-center gap-x-4 border-b border-border last:border-b-0 sm:grid-cols-[minmax(0,1fr)_150px_auto] lg:grid-cols-[minmax(0,1fr)_150px_minmax(0,180px)_auto]">
            <span className="flex min-w-0 items-center gap-3">
              <WorkstationIcon ws={ws} className={cn("size-5 shrink-0 text-muted-foreground", !online && "opacity-50")} />
              <span className="min-w-0 py-2">
                <strong className={cn("block truncate font-medium", !online && "text-muted-foreground")}>{ws.name}</strong>
                <UsageLine ws={ws} />
              </span>
            </span>
            <span className="flex items-center gap-2 text-sm max-sm:hidden">
              <span className={cn("size-[7px] shrink-0 rounded-full", DOT[status] ?? "bg-warning")} aria-hidden />
              <span className={cn("truncate", !online && "text-muted-foreground")}>{status}</span>
            </span>
            <span className="readout truncate text-right max-lg:hidden" title={fact(ws)}>{fact(ws)}</span>
            <span className="flex items-center justify-end gap-1">
              <span className="sr-only sm:hidden">{status}</span>
              {online && (
                <Button size="sm" variant="outline" className={cn("min-w-[84px]", ws.in_use_self && "border-foreground bg-foreground text-background hover:bg-foreground/90 hover:text-background dark:bg-foreground dark:hover:bg-foreground/90")} onClick={() => onConnect(ws)} aria-label={`${ws.in_use_self ? "Resume" : "Connect"} ${ws.name}`}>
                  {ws.in_use_self ? "Resume" : "Connect"}
                </Button>
              )}
              <RowMenu name={ws.name} onDetails={() => onDetails(ws)} />
            </span>
          </li>
        );
      })}
    </ul>
  );
}
