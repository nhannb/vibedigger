export const libraryTabs = ["artists", "albums", "tracks"] as const;
export type LibraryTab = (typeof libraryTabs)[number];

export function isLibraryTab(value: string): value is LibraryTab {
  return libraryTabs.some((tab) => tab === value);
}

/** The address after "#/": a page name, an argument, and a query. */
function read() {
  if (location.hash === "#/check") history.replaceState(history.state, "", "#/tidy/check");
  const [path, query] = location.hash.replace(/^#\//, "").split("?");
  const [page, argument = ""] = (path || "library").split("/");
  const params = new URLSearchParams(query);
  return {
    page: isLibraryTab(page) ? "library" : page,
    argument: isLibraryTab(page) ? page : argument,
    search: [
      params.get("search") ?? "",
      ...(page === "tracks" || (page === "library" && argument === "tracks")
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
  return withQuery([route.page, route.argument].filter(Boolean).join("/"), search, at);
}

export function libraryAddress(tab: string, search: string) {
  return withQuery(tab ? `library/${tab}` : "library", search, 0);
}

function withQuery(path: string, search: string, at: number) {
  const query = new URLSearchParams();
  if (search) query.set("search", search);
  if (at > 0) query.set("page", String(at));
  return `#/${path}${query.size ? `?${query}` : ""}`;
}
