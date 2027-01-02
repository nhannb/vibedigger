/** What the player's controls need from the page, apart from the page. */

/** The maximum first: a range input cuts a value to the maximum it has at that moment. */
export function place(input: { max: string; value: string }, max: number, value: number) {
  input.max = String(max);
  input.value = String(value);
}

/** Escape in a field or a dialog is theirs. A slider has no use for it. */
export const keepsEscape = (field: { tag: string; type?: string; inDialog: boolean }) =>
  field.inDialog ||
  field.tag === "TEXTAREA" ||
  field.tag === "SELECT" ||
  (field.tag === "INPUT" && field.type !== "range");
