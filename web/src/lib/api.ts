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
  /** For a song without a file: an album that has it, or may have it. */
  elsewhere: { album_id: number; album: string; unsure: boolean } | null;
}

export interface Edition {
  id: number;
  title: string;
  release_date: string | null;
  songs: number | null;
  source: string | null;
  has_files: boolean;
  is_target: boolean;
  is_locked: boolean;
}

export type AlbumDetail = Album & {
  cover_url: string | null;
  needs_songs: boolean;
  editions: Edition[];
  songs: Song[];
};

/** An album with all its editions. The id is that of the edition to complete. */
export interface Card {
  id: number;
  title: string;
  kind: Album["kind"];
  release_date: string | null;
  cover_url: string | null;
  also: string[];
  source: string | null;
  editions: number;
  edition: string | null;
  songs: number | null;
  owned: number;
  elsewhere: number;
}

/** Who the artist is at one service. */
export interface Source {
  id: string;
  name: string;
  is_base: boolean;
  page_url: string | null;
  basis: "linked" | "name" | "user" | null;
}

export interface ArtistDetail {
  id: number;
  name: string;
  image_url: string | null;
  genres: string[];
  followed: boolean;
  reading: boolean;
  checked_at: number | null;
  error: string | null;
  about: { text: string; source: string; url: string } | null;
  similar: { name: string; mbid: string | null; id: number | null }[];
  sources: Source[];
  albums: Card[];
}

export interface Candidate {
  id: string;
  name: string;
  image_url: string | null;
  note: string | null;
  weight: number;
  page_url: string;
}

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

async function ask(path: string, options?: RequestInit) {
  const answer = await fetch(`/api/${path}`, options);
  if (answer.status === 404) throw new Error("This does not exist.");
  if (answer.status === 502) throw new Error(`The service did not answer: ${await answer.text()}.`);
  if (!answer.ok) throw new Error("The app could not answer. Its log says why.");
  return answer;
}

export async function get<T>(path: string): Promise<T> {
  return (await ask(path)).json();
}

/** The id of an artist, who gets a page if there is none yet. */
export async function addArtist(artist: { name: string; mbid: string | null }): Promise<number> {
  const answer = await ask("artists", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ name: artist.name, mbid: artist.mbid }),
  });
  return (await answer.json()).id;
}

export async function send(method: "POST" | "PUT" | "DELETE", path: string, body?: unknown) {
  await ask(path, {
    method,
    headers: body === undefined ? {} : { "content-type": "application/json" },
    body: JSON.stringify(body),
  });
}

export async function startScan(acceptMissing: boolean) {
  await fetch(`/api/scan?accept_missing=${acceptMissing}`, { method: "POST" });
}
