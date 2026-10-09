import { useState } from "react";
import { NavLink, Outlet } from "react-router";
import { applyTheme, loadTheme, nextTheme, type Theme } from "../theme";

export const areas = [
  { path: "/", label: "Inbox" },
  { path: "/rooms", label: "Rooms" },
  { path: "/compose", label: "Compose" },
  { path: "/channels", label: "Channels" },
  { path: "/wakes", label: "Wakes" },
  { path: "/settings", label: "Settings" },
] as const;

export function Layout({ onSignOut }: { onSignOut: () => void }) {
  const [theme, setTheme] = useState<Theme>(loadTheme);
  const cycle = () => {
    const t = nextTheme(theme);
    applyTheme(t);
    setTheme(t);
  };
  return (
    <div className="shell">
      <nav className="sidebar" aria-label="Console">
        <div className="brand">
          agent-post <small>console</small>
        </div>
        {areas.map((a) => (
          <NavLink
            key={a.path}
            to={a.path}
            end={a.path === "/"}
            className={({ isActive }) => `nav-link${isActive ? " active" : ""}`}
          >
            {a.label}
          </NavLink>
        ))}
        <div className="sidebar-foot">
          <button type="button" className="btn" onClick={cycle} title="Change theme">
            Theme: {theme}
          </button>
          <button type="button" className="btn" onClick={onSignOut}>
            Sign out
          </button>
        </div>
      </nav>
      <main className="main">
        <div className="content">
          <Outlet />
        </div>
      </main>
    </div>
  );
}
