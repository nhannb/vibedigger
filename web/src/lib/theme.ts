/** The colours of the pages, kept in this browser. The layout is the same in all of them. */
/** The keys are what browsers have stored, so a new name must not change them. */
export const themes = { green: "Dark", paper: "Light", ng: "NG+" };

export type Theme = keyof typeof themes;

const key = "theme";

export function savedTheme(): Theme {
  const saved = localStorage.getItem(key);
  return saved === "ng" || saved === "paper" ? saved : "green";
}

export function useTheme(theme: Theme) {
  document.documentElement.dataset.theme = theme;
  localStorage.setItem(key, theme);
}
