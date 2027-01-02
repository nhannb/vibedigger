import { get, type Page } from "./api.ts";
export type Summary = {
  server: string | null;
  sync: boolean;
  pending: boolean;
  synced_at: number | null;
  sync_error: string | null;
  id: number;
  name: string;
  songs: number;
  ms: number;
  covers: string[];
};
export type Song = {
  id: number;
  title: string;
  artist: string;
  album: string;
  ms: number | null;
  file: number | null;
  path: string | null;
  album_id: number;
  artist_id: number;
};
export const picker = $state<{ item?: { track: number } | { album: number }; revision: number }>({
  revision: 0,
});
export async function all<T>(path: string) {
  const items: T[] = [];
  for (let page = 0; ; page++) {
    const result = await get<Page<T>>(path + "?page=" + page);
    items.push(...result.items);
    if (items.length >= result.total || !result.items.length) return items;
  }
}
