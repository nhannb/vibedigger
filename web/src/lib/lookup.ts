/** Finds the file of a kept song again, as files and albums change. */
import type { AlbumDetail, Page, TrackHit } from "./api.ts";
import { fileFor, type Song } from "./queue.ts";

export type Found = { file: number; albumId?: number; album?: string; artistId?: number };

export async function lookUp(
  song: Pick<Song, "track" | "albumId" | "file">,
  get: <T>(path: string) => Promise<T>,
): Promise<Found | undefined> {
  // Its album first: that keeps the copy that was chosen, and knows a file on another edition.
  let rows: AlbumDetail["songs"] = [];
  try {
    rows = (await get<AlbumDetail>(`albums/${song.albumId}`)).songs;
  } catch (reason) {
    // `fetch` throws a TypeError when the server cannot be reached. Else the album is gone.
    if (reason instanceof TypeError) throw reason;
  }
  const file = fileFor(rows, song.track, song.file);
  if (file !== undefined) return { file };
  // The song may be on another album now.
  const [hit] = (await get<Page<TrackHit>>(`tracks?id=${song.track}`)).items;
  if (!hit || hit.file_id === null) return;
  return { file: hit.file_id, albumId: hit.album_id, album: hit.album, artistId: hit.artist_id };
}
