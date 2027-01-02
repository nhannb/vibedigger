/** Asking before a page with unsaved changes is left: by a link, by Back or by Forward. */

type Entries = Pick<History, "state" | "replaceState" | "go">;

const place = (state: unknown) => (state as { place?: number } | null)?.place;

/**
 * Call what this gives at each change of address. False: the move was taken back, and
 * `ask` was given the way to make it after all. Each entry is numbered, to know which way
 * the move went, so others keep `history.state` when they replace an entry.
 */
export function traveller(history: Entries) {
  const mark = (at: number) =>
    history.replaceState({ ...(history.state as object | null), place: at }, "");
  let at = place(history.state) ?? 0;
  mark(at);
  let freed = false;
  return (hold: () => boolean, ask: (leave: () => void) => void) => {
    const known = place(history.state);
    const to = known ?? at + 1;
    if (known === undefined) mark(to);
    const by = to - at;
    if (by && !freed && hold()) {
      history.go(-by);
      ask(() => {
        freed = true;
        history.go(by);
      });
      return false;
    }
    freed = false;
    at = to;
    return true;
  };
}
