// Theme choice: follow the system, or force light or dark. Remembered in this
// browser only.

export type Theme = "system" | "light" | "dark";
const key = "agent-post.theme";

export function loadTheme(): Theme {
  try {
    const t = localStorage.getItem(key);
    if (t === "light" || t === "dark" || t === "system") return t;
  } catch {
    // storage unavailable: follow the system
  }
  return "system";
}

export function applyTheme(t: Theme) {
  const root = document.documentElement;
  if (t === "system") root.removeAttribute("data-theme");
  else root.setAttribute("data-theme", t);
  try {
    localStorage.setItem(key, t);
  } catch {
    // not remembered; still applied
  }
}

export function nextTheme(t: Theme): Theme {
  return t === "system" ? "light" : t === "light" ? "dark" : "system";
}
