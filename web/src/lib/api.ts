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
  image_url: string | null;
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

export type ListedAlbum = Album & { cover_url: string | null };

/** One file of a song, or a song without a file. */
export interface Song {
  track_id: number;
  file_id: number | null;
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
  /** You deleted it, and nothing fetches it by itself. */
  deleted: boolean;
  /** For a song without a file: an album that has it, or may have it. */
  elsewhere: { album_id: number; album: string; file_id: number; unsure: boolean } | null;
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

interface Service {
  id: string;
  name: string;
}

export interface FoundArtist extends Omit<Candidate, "weight"> {
  /** The artist here, if it is surely the same. */
  known: number | null;
}

/** An album at a service. */
export interface Release {
  source: string;
  id: string;
  title: string;
  kind: Album["kind"];
  date: string | null;
  tracks: number | null;
  explicit: boolean | null;
  cover_url: string | null;
}

export interface FoundAlbum {
  artist_id: string;
  artist: string;
  release: Release;
  edition?: string;
  known: number | null;
}

export interface Found {
  /** Who answered, if anybody found something. */
  source: Service | null;
  others: Service[];
  artists: FoundArtist[];
  albums: FoundAlbum[];
  trouble: string[];
}

export interface SameName {
  id: number;
  name: string;
  albums: number;
  followed: boolean;
  is_matched: boolean;
}

/** A new page's id, or a question about artists with the same name. */
export interface Opened {
  artist?: number;
  album?: number;
  ask?: { name: string; artists: SameName[] };
}

/** An album in the import folder. */
export interface ImportCard {
  id: number;
  folder: string;
  /** What the files say. */
  artist: string | null;
  title: string;
  files: number;
  matched_artist: string | null;
  matched_title: string | null;
  matched: number;
  looked: boolean;
  error: string | null;
  score: number | null;
}

export interface ImportList extends Page<ImportCard> {
  folder: string;
  problem: string | null;
  looking: boolean;
}

export interface ImportFile extends Quality {
  id: number;
  path: string;
  title: string;
  disc: number | null;
  number: number | null;
  duration_ms: number | null;
  size: number;
  read_error: string | null;
  /** The position in the list of songs. */
  song: number | null;
  /** How its last import went. */
  state: DownloadState | null;
  error: string | null;
}

/** What an import does with one file. */
export interface ImportStep {
  file: number;
  song: number;
  path: string;
  existing: (Quality & { id: number; path: string; size: number }) | null;
  elsewhere: { album_id: number; album: string; unsure: boolean } | null;
}

export interface ImportDetail extends ImportCard {
  looking: boolean;
  /** Where releases are looked up. */
  services: Service[];
  release: Omit<FoundAlbum, "known"> | null;
  songs: { disc: number; number: number; title: string; duration_ms: number | null }[];
  others: Omit<FoundAlbum, "known">[];
  files_in_folder: ImportFile[];
  plan: {
    artist: SameName | null;
    namesakes: SameName[];
    is_undecided: boolean;
    files: ImportStep[];
  } | null;
}

export type Problem = "missing" | "unreadable" | "untagged";

export interface ProblemFile {
  id: number;
  track_id: number | null;
  title: string | null;
  path: string;
  reason: string | null;
}

export interface Library extends Record<Problem, number> {
  version: string;
  artists: number;
  albums: number;
  tracks: number;
  files: number;
  downloading: number;
  quarantined: number;
  wanted: number;
  latest: {
    id: number;
    title: string;
    artist: string;
    cover_url: string | null;
    added_at: number;
  }[];
  can_download: boolean;
  has_torrents: boolean;
  can_identify: boolean;
  scan: {
    running: boolean;
    done: number;
    total: number;
    finished_at: number | null;
    last: { error?: string; can_accept?: boolean } | null;
  };
}

export type DownloadState =
  | "queued"
  | "searching"
  | "choosing"
  | "transferring"
  | "checking"
  | "importing"
  | "done"
  | "quarantined"
  | "failed"
  | "cancelled";

export interface Download {
  id: number;
  track_id: number | null;
  album_id: number | null;
  title: string;
  artist: string;
  reason: "missing" | "upgrade" | "manual";
  /** From the import folder. */
  is_import: boolean;
  is_torrent: boolean;
  verify_state: string | null;
  verify_reason: string | null;
  state: DownloadState;
  size: number | null;
  done_bytes: number;
  queue_place: number | null;
  user: string | null;
  file: string | null;
  error: string | null;
  updated_at: number;
}

export interface Quality {
  format: string;
  bitrate: number | null;
  sample_rate: number | null;
  bit_depth: number | null;
}

/** A file that somebody shares, and why it is of no use if so. */
export interface Offer {
  user: string;
  path: string;
  size: number;
  quality: Quality;
  seconds: number | null;
  is_locked: boolean;
  has_free_slot: boolean;
  queue: number;
  speed: number;
  refusal: string | null;
}

export type DownloadDetail = Download & { candidates: Offer[] };

/** A file in the quarantine or the recycle bin. */
export interface PutAside {
  id: number;
  title: string;
  artist: string;
  reason: string;
  size: number;
  source: string | null;
  created_at: number;
}

export interface Target {
  label: string;
  format: string | null;
  bit_depth: number | null;
  min_sample_rate: number | null;
  max_sample_rate: number | null;
  min_bitrate: number | null;
}

export type Task = "rename" | "retag" | "duplicates" | "merge" | "lyrics";

export interface Suggestion {
  name: string;
  mbid: string | null;
  /** Who led to it, and the share of each. */
  because: [string, number][];
}

export interface Discovery {
  checked_at: number;
  history: string;
  error: string | null;
  artists: Suggestion[];
  shelves: { seed: string; artists: Suggestion[] }[];
  running: boolean;
  follows: boolean;
  /** Stored pictures of suggested artists, by MusicBrainz id. */
  portraits: Record<string, string>;
  releases: (Album & { cover_url: string | null; songs: number | null })[];
}

/** What a library task would change, or did. */
export interface Plan {
  id: number;
  task: Task;
  state: "making" | "ready" | "applying" | "done" | "undone";
  note: string | null;
  created_at: number;
  applied_at: number | null;
  changes: number;
  chosen: number;
  done: number;
  skipped: number;
}

/** An applied plan with files that can still go back. */
export interface Run {
  id: number;
  task: Task;
  applied_at: number;
  files: number;
  album: string;
  albums: number;
}

/** The songs at each point of the search for lyrics. */
export interface LyricsCount {
  waiting: number;
  found: number;
  instrumental: number;
  none: number;
  stuck: boolean;
}

export interface Change {
  id: number;
  path: string;
  to: string | null;
  /** Each as its name, what the file says, and what it should say. */
  tags: [string, string, string][];
  keeps: string | null;
  note: string | null;
  chosen: boolean;
  state: "planned" | "done" | "skipped";
  error: string | null;
}

export interface Preferences {
  targets: Target[];
  good_enough: number;
  upgrade: boolean;
  verification: string;
  max_mb: number;
  lossless_mb_min: number;
  lossy_mb_min: number;
  template: string;
  lyrics: boolean;
  links: boolean;
  seed_ratio: number | null;
  seed_hours: number | null;
  whole_albums: boolean;
  preferred_media: string;
  preferred_country: string;
  replaygain: boolean;
  genres: boolean;
  automatic: Record<Task, boolean>;
}

export type ConnectionId = "slskd" | "prowlarr" | "qbittorrent";

export interface Connections {
  can_change: boolean;
  /** Set up in the settings file, or not. No key or address comes with it. */
  plex: boolean;
  acoustid: boolean;
  services: {
    id: ConnectionId;
    is_changed: boolean;
    problem: string | null;
    values: Record<string, string>;
    secrets_set: string[];
  }[];
}

async function ask(path: string, options?: RequestInit) {
  const answer = await fetch(`/api/${path}`, options);
  if (answer.status === 401) location.reload();
  if (answer.status === 404) throw new Error("This does not exist.");
  if (answer.status === 502) throw new Error(`The service did not answer: ${await answer.text()}.`);
  if (answer.status === 409) throw new Error(`${await answer.text()}.`);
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

/** The same for a request that answers something. */
export async function call<T>(
  method: "POST" | "PUT" | "DELETE" | "DELETE",
  path: string,
  body?: unknown,
): Promise<T> {
  const answer = await ask(path, {
    method,
    headers: body === undefined ? {} : { "content-type": "application/json" },
    body: JSON.stringify(body),
  });
  return answer.json();
}

export async function startScan(acceptMissing: boolean) {
  await fetch(`/api/scan?accept_missing=${acceptMissing}`, { method: "POST" });
}

/** The check for damaged files. */
export interface Health {
  running: boolean;
  done: number;
  total: number;
  damaged: number;
}

/** One torrent that a search for an album found. */
export interface TorrentOffer {
  id: string;
  title: string;
  indexer: string;
  size: number;
  seeders: number | null;
  /** The format that the title states. */
  quality: string | null;
  refusal: string | null;
}

export interface TrackHit {
  cover_url: string | null;
  id: number;
  title: string;
  artist: string;
  album: string;
  album_id: number;
  year: string;
  artist_id: number;
  file_id: number | null;
}
