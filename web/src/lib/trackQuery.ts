export function parseTracks(text: string) {
  const params = new URLSearchParams();
  const title = text
    .replace(/(?:^|\s)(artist|album|year):("(?:[^"\\]|\\.)*"|[^\s"]+)/gi, (_, key, value) => {
      params.set(
        key.toLowerCase(),
        value.startsWith('"') ? value.slice(1, -1).replace(/\\(.)/g, "$1") : value,
      );
      return "";
    })
    .trim();
  if (title) params.set("search", title);
  return params;
}
