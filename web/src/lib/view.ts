/** A view over the whole page has a history entry of its own, so that Back closes it. */
type Entries = Pick<History, "state" | "pushState" | "back">;

export const covered = (history: Pick<History, "state">) =>
  (history.state as { covered?: boolean } | null)?.covered === true;

/** What else the entry holds stays: the settings number their entries (see `leave.ts`). */
export const cover = (history: Entries) =>
  history.pushState({ ...(history.state as object | null), covered: true }, "");

/**
 * What a move through the history does to the view. Forward onto the entry of a view that
 * is closed would show nothing, so it is taken back.
 */
export function popped(history: Entries, open: boolean, close: () => void) {
  if (covered(history)) {
    if (!open) history.back();
  } else if (open) close();
}

/** Takes the entry away, unless Back or a link has done that. */
export function uncover(history: Entries) {
  if (covered(history)) history.back();
}
