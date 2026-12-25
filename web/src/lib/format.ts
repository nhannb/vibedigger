import type { Album, Song } from "./api.ts";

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
  const rate = song.sample_rate ? `${song.sample_rate / 1000} kHz` : "";
  const detail = song.bit_depth
    ? `${song.bit_depth}-bit ${rate}`
    : song.bitrate
      ? `${song.bitrate} kbit/s`
      : rate;
  return `${song.format?.toUpperCase()} ${detail}`;
}

export function ago(seconds: number) {
  const hours = Math.floor((Date.now() / 1000 - seconds) / 3600);
  if (hours < 1) return "less than an hour ago";
  return hours < 48 ? `${count(hours, "hour")} ago` : `${count(Math.floor(hours / 24), "day")} ago`;
}
