/** The settings that differ from what is saved, by name. */
export function changes(saved: object, now: object): string[] {
  const before = saved as Record<string, unknown>;
  const after = now as Record<string, unknown>;
  const keys = new Set([...Object.keys(before), ...Object.keys(after)]);
  return [...keys].flatMap((key) => {
    const [old, value] = [before[key] ?? "", after[key] ?? ""];
    // A group, as the automatic tasks, counts one by one. A list counts as one.
    if (typeof old === "object" && typeof value === "object" && !Array.isArray(old))
      return changes(old as object, value as object).map((name) => `${key}.${name}`);
    return JSON.stringify(old) === JSON.stringify(value) ? [] : [key];
  });
}
