import { useQuery } from "@tanstack/react-query";
import { api } from "@/api/client";
import { toTile } from "@/lib/service-tiles";

/** Enabled app tiles, shared by the header readout and the Apps count (one cache entry).
 *  ponytail: AppsGrid still runs its own 30 s poll; fold it onto this hook if the double fetch matters. */
export function useServiceTiles() {
  return useQuery({
    queryKey: ["service-tiles"],
    queryFn: async () => (await api.listServiceTiles()).map(toTile).filter((t) => t.enabled),
    refetchInterval: 30_000,
  });
}
