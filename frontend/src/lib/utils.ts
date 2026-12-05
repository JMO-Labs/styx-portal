import { type ClassValue, clsx } from "clsx";
import { twMerge } from "tailwind-merge";

export function cn(...inputs: ClassValue[]) {
  return twMerge(clsx(inputs));
}

export function formatDuration(seconds: number | null | undefined): string {
  if (seconds == null || !Number.isFinite(seconds) || seconds < 0) return "—";
  if (seconds < 60) return `${Math.floor(seconds)}s`;
  if (seconds < 3600) return `${Math.floor(seconds / 60)}m`;
  const h = Math.floor(seconds / 3600);
  const m = Math.floor((seconds % 3600) / 60);
  return m > 0 ? `${h}h ${m}m` : `${h}h`;
}

export function slugify(text: string): string {
  return text
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-|-$/g, "");
}

/** Extract the LinuxServer image short-name from a docker image ref, or null.
 * e.g. "lscr.io/linuxserver/firefox:latest" -> "firefox". Non-LSIO images -> null. */
export function linuxserverImageName(image: string): string | null {
  const m = image.match(/(?:lscr\.io\/)?linuxserver\/([^:@/]+)/i);
  return m ? m[1]! : null;
}

export function shortError(msg: string, max = 140): string {
  return msg.length > max ? msg.slice(0, max - 1) + "…" : msg;
}

/** "5m ago", "3h ago", "2d ago" from an ISO timestamp. */
export function timeAgo(iso: string) {
  const mins = Math.max(0, Math.floor((Date.now() - new Date(iso).getTime()) / 60000));
  if (mins < 1) return "just now";
  if (mins < 60) return `${mins}m ago`;
  const hrs = Math.floor(mins / 60);
  if (hrs < 24) return `${hrs}h ago`;
  return `${Math.floor(hrs / 24)}d ago`;
}

/** User docs ("Use" path); one place to change for forks. */
export const DOCS = "https://jmo-labs.github.io/styx-portal/use";
