import { Monitor, Moon, Sun, Waves } from "lucide-react";
import { useAuth } from "@/hooks/use-auth";
import { useTheme, type Theme } from "@/theme/ThemeProvider";
import { Tooltip, TooltipTrigger, TooltipContent } from "@/components/ui/tooltip";
import { OpeningMenu } from "@/components/layout/opening-menu";
import { cn } from "@/lib/utils";
import { useServiceTiles } from "@/hooks/use-service-tiles";

function ThemeToggle({ theme, cycle }: { theme: Theme; cycle: () => void }) {
  const Icon = theme === "dark" ? Moon : theme === "light" ? Sun : Monitor;

  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <button onClick={cycle} className="inline-flex size-9 max-md:hidden items-center justify-center rounded-md hover:bg-secondary outline-none focus-visible:ring-2 focus-visible:ring-ring" aria-label="Toggle theme">
          <Icon className="h-4 w-4" />
        </button>
      </TooltipTrigger>
      <TooltipContent>Theme: {theme}</TooltipContent>
    </Tooltip>
  );
}

export type HeaderTab = "home" | "admin";

export function Header({ activeTab, onTabChange }: { activeTab: HeaderTab; onTabChange: (tab: HeaderTab) => void }) {
  const { user, logout } = useAuth();
  const { theme, setTheme } = useTheme();
  const { data: apps } = useServiceTiles();
  const up = apps?.filter((a) => !a.needs_setup && a.up !== false).length ?? 0;
  function cycle() {
    const order: Theme[] = ["light", "dark", "system"];
    setTheme(order[(order.indexOf(theme) + 1) % order.length]!);
  }
  const tabs: { id: HeaderTab; label: string }[] = [
    { id: "home", label: "Home" },
    // Non-admins have no Admin tab; the same panel serves their account settings.
    { id: "admin", label: user?.role === "admin" ? "Admin" : "Settings" },
  ];

  return (
    <header className="flex h-16 items-center gap-3 border-b border-border bg-background px-4 md:gap-8 md:px-8">
      <div className="flex shrink-0 items-center gap-2 whitespace-nowrap text-base font-semibold tracking-tight">
        <Waves className="size-5 text-primary" aria-hidden />
        <span className="max-[359px]:sr-only">Styx</span>
      </div>
      <nav className="flex gap-1" aria-label="Main">
        {tabs.map((t) => (
          <button
            key={t.id}
            onClick={() => onTabChange(t.id)}
            aria-current={activeTab === t.id ? "page" : undefined}
            className={cn(
              "rounded-md px-3 py-1.5 font-medium outline-none transition-colors hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring max-md:min-h-11",
              activeTab === t.id ? "bg-accent text-foreground" : "text-muted-foreground",
            )}
          >
            {t.label}
          </button>
        ))}
      </nav>
      {user && (
        <div className="ml-auto flex items-center gap-2">
          {!!apps?.length && <span className="readout mr-3 max-md:hidden" role="status">{up} of {apps.length} apps up</span>}
          <OpeningMenu username={user.username} onLogout={() => logout()} onToggleTheme={cycle} />
          <button onClick={() => logout()} className="inline-flex min-h-9 max-md:hidden items-center rounded-md px-2.5 text-sm text-muted-foreground hover:bg-secondary hover:text-foreground outline-none focus-visible:ring-2 focus-visible:ring-ring">Log out</button>
        </div>
      )}
      <ThemeToggle theme={theme} cycle={cycle} />
    </header>
  );
}
