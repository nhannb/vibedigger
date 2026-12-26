/** The address after "#/": a page name, an argument, and a query. */
function read() {
  if (location.hash === "#/check") history.replaceState(null, "", "#/tidy/check");
  const [path, query] = location.hash.replace(/^#\//, "").split("?");
  const [page, argument = ""] = (path || "artists").split("/");
  const params = new URLSearchParams(query);
  return {
    page,
    argument,
    search: [
      params.get("search") ?? "",
      ...(page === "tracks"
        ? ["artist", "album", "year"].map((key) =>
            params.get(key) ? key + ":" + JSON.stringify(params.get(key)) : "",
          )
        : []),
    ]
      .filter(Boolean)
      .join(" "),
    at: Math.max(0, Number.parseInt(params.get("page") ?? "0") || 0),
  };
}

export const route = $state(read());

export function follow() {
  Object.assign(route, read());
}

/** The current page's address with another search or page number. */
export function address(search: string, at: number) {
  const query = new URLSearchParams();
  if (search) query.set("search", search);
  if (at > 0) query.set("page", String(at));
  const path = [route.page, route.argument].filter(Boolean).join("/");
  return `#/${path}${query.size ? `?${query}` : ""}`;
}
