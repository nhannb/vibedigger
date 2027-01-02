/** A view over the whole page has a history entry of its own, so that Back closes it. */
type Entries = Pick<History, "state" | "pushState" | "back">;

export const covered = (history: Pick<History, "state">) =>
  (history.state as { covered?: boolean } | null)?.covered === true;

/** What else the entry holds stays: the settings number their entries (see `leave.ts`). */
export const cover = (history: Entries) =>
  history.pushState({ ...(history.state as object | null), covered: true }, "");

/** Takes the entry away, unless Back or a link has done that. */
export function uncover(history: Entries) {
  if (covered(history)) history.back();
}
