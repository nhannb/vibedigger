import type { Download } from "./api.ts";
import { megabytes } from "./format.ts";

const words = {
  queued: "Waiting for its turn",
  searching: "Searching",
  choosing: "Waiting for you to pick a file",
  checking: "Checking the file",
  importing: "Moving it into the library",
  done: "Done",
  quarantined: "Nothing passed the check",
  failed: "Not found",
  cancelled: "Cancelled",
};

/** What a download is doing, in words. */
export function progress(download: Download): string {
  if (download.is_import && download.state === "failed") return "Not imported";
  if (download.state !== "transferring") return words[download.state];
  if (download.queue_place !== null) return `Number ${download.queue_place} in the queue`;
  if (download.done_bytes === 0) {
    return download.is_torrent ? "Waiting for the torrent" : "Waiting for the other side";
  }
  const done = megabytes(download.done_bytes);
  return download.size ? `${done} of ${megabytes(download.size)}` : done;
}

export const isRunning = (download: Pick<Download, "state">) =>
  ["queued", "searching", "transferring", "checking", "importing"].includes(download.state);
