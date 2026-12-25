/** The look of the pages, kept in this browser. */
export type Theme = "green" | "ng";

const key = "theme";

export function savedTheme(): Theme {
  return localStorage.getItem(key) === "ng" ? "ng" : "green";
}

export function useTheme(theme: Theme) {
  document.documentElement.dataset.theme = theme;
  localStorage.setItem(key, theme);
}
