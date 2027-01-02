import type { Album, Quality, Song } from "./api.ts";

export const number = (value: number) => value.toLocaleString("en");

export const count = (value: number, one: string) =>
  `${number(value)} ${value === 1 ? one : `${one}s`}`;

export const year = (date: string | null) => date?.slice(0, 4) ?? "";

export const kind = (album: Pick<Album, "kind">) =>
  album.kind === "ep" ? "EP" : album.kind[0].toUpperCase() + album.kind.slice(1);

export function length(ms: number | null) {
  if (ms === null) return "";
  const seconds = Math.round(ms / 1000);
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}`;
}

export function quality(song: Song) {
  if (song.path === null) return "Not in the library";
  return sound({ ...song, format: song.format ?? "" });
}

export function sound(quality: Quality) {
  const rate = quality.sample_rate ? `${quality.sample_rate / 1000} kHz` : "";
  const detail = quality.bit_depth
    ? `${quality.bit_depth}-bit ${rate}`
    : quality.bitrate
      ? `${quality.bitrate} kbit/s`
      : rate;
  return `${quality.format.toUpperCase()} ${detail}`;
}

export const megabytes = (bytes: number) => `${(bytes / 1_000_000).toFixed(1)} MB`;

/** The first letters of the first two words, by character, so that no letter is cut in half. */
export const initials = (name: string) =>
  name
    .split(/\s+/)
    .filter(Boolean)
    .slice(0, 2)
    .map((word) => Array.from(word)[0])
    .join("")
    .toUpperCase();

/** The name at the end of a path from any system. */
export const fileName = (path: string) => path.split(/[\\/]/).pop() ?? path;

export function ago(seconds: number) {
  const hours = Math.floor((Date.now() / 1000 - seconds) / 3600);
  if (hours < 1) return "less than an hour ago";
  return hours < 48 ? `${count(hours, "hour")} ago` : `${count(Math.floor(hours / 24), "day")} ago`;
}

/** The time of day, with the date if that was not today. */
export function clock(seconds: number) {
  const date = new Date(seconds * 1000);
  const time = date.toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });
  if (date.toDateString() === new Date().toDateString()) return time;
  return `${date.toLocaleDateString("en-GB", { day: "numeric", month: "short" })} ${time}`;
}
