export interface Page<T> {
  total: number;
  page_size: number;
  items: T[];
}

export interface Artist {
  id: number;
  name: string;
  albums: number;
  tracks: number;
}

export interface Album {
  id: number;
  title: string;
  kind: "album" | "ep" | "single" | "compilation";
  release_date: string | null;
  artist_id: number;
  artist: string;
  tracks: number;
}

/** One file of a song, or a song without a file. */
export interface Song {
  track_id: number;
  disc: number;
  number: number | null;
  title: string;
  artist: string;
  path: string | null;
  format: string | null;
  bitrate: number | null;
  sample_rate: number | null;
  bit_depth: number | null;
  duration_ms: number | null;
  missing: boolean;
}

export type AlbumDetail = Album & { songs: Song[] };

export type Problem = "missing" | "unreadable" | "untagged";

export interface ProblemFile {
  path: string;
  reason: string | null;
}

export interface Library extends Record<Problem, number> {
  artists: number;
  albums: number;
  tracks: number;
  files: number;
  scan: {
    running: boolean;
    done: number;
    total: number;
    finished_at: number | null;
    last: { error?: string; can_accept?: boolean } | null;
  };
}

export async function get<T>(path: string): Promise<T> {
  const answer = await fetch(`/api/${path}`);
  if (answer.status === 404) throw new Error("This does not exist.");
  if (!answer.ok) throw new Error("The app could not answer. Its log says why.");
  return answer.json();
}

export async function startScan(acceptMissing: boolean) {
  await fetch(`/api/scan?accept_missing=${acceptMissing}`, { method: "POST" });
}
