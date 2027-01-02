/** What the settings page says, apart from the page so that it can be tested. */
import type { Preferences } from "./api.ts";

/** Each task that runs without asking: its name, and what turning it on will change. */
export const tasks = {
  rename: [
    "Rename files after the template",
    "Renames and moves your files to match the template under Library. Lyrics move along.",
  ],
  retag: [
    "Correct tags",
    "Rewrites the tags of your files to match what the providers list. This cannot be undone.",
  ],
  duplicates: [
    "Recycle surplus copies of a song",
    "Keeps the best file of a song that you have more than once. The others go to the recycle bin for 30 days.",
  ],
  merge: [
    "Move songs to the edition that is being completed",
    "Moves songs from other editions and singles to that edition, and gives them its tags.",
  ],
  lyrics: [
    "Fetch missing lyrics",
    "Adds a lyrics file beside each song that has none. Lyrics that are there are never replaced.",
  ],
} satisfies Record<keyof Preferences["automatic"], readonly [string, string]>;

const whole = (value: number, least: number) => Number.isInteger(value) && value >= least;

const LIMITS = [
  ["max_mb", "Track limit"],
  ["lossless_mb_min", "Lossless"],
  ["lossy_mb_min", "Lossy"],
] as const;

/**
 * The first number that the server would refuse, with the group that shows its field. The
 * browser checks only the fields of the open group.
 */
export function unusable(preferences: Preferences) {
  const found = (field: keyof Preferences, message: string) => ({
    group: "Downloads" as const,
    field,
    message,
  });
  for (const [field, name] of LIMITS) {
    if (!whole(preferences[field], 1))
      return found(field, `${name} needs a whole number, 1 or more.`);
  }
  const { seed_ratio: ratio, seed_hours: hours } = preferences;
  if (ratio !== null && !(ratio >= 0))
    return found("seed_ratio", "The ratio cannot be below zero.");
  if (hours !== null && !whole(hours, 0))
    return found("seed_hours", "The hours need a whole number, or nothing.");
}

/** What the question before leaving says: how many settings changed, and typed connections. */
export function leaveText(count: number, typed: string[]) {
  const what = `what you typed for ${typed.join(" and ")}`;
  if (!typed.length) return "Your changes to the settings have not been saved.";
  if (!count) return `W${what.slice(1)} has not been saved.`;
  return `Your changes to the settings, and ${what}, have not been saved.`;
}
