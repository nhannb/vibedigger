/** A view over the whole page has a history entry of its own, so that Back closes it. */
type Entries = Pick<History, "state" | "pushState" | "back">;

export const covered = (history: Pick<History, "state">) =>
  (history.state as { covered?: boolean } | null)?.covered === true;

export const cover = (history: Entries) => history.pushState({ covered: true }, "");

/** Takes the entry away, unless Back or a link has done that. */
export function uncover(history: Entries) {
  if (covered(history)) history.back();
}
