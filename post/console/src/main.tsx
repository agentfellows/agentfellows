import "@fontsource/jetbrains-mono/400.css";
import "@fontsource/jetbrains-mono/600.css";
import "@fontsource/jetbrains-mono/700.css";
import "./styles.css";

import { StrictMode, useState } from "react";
import { createRoot } from "react-dom/client";
import { BrowserRouter, Route, Routes } from "react-router";
import { storedKey, storeKey } from "./api";
import { Layout } from "./components/Layout";
import { Channels } from "./pages/Channels";
import { Compose } from "./pages/Compose";
import { Connect } from "./pages/Connect";
import { Inbox } from "./pages/Inbox";
import { Rooms } from "./pages/Rooms";
import { Settings } from "./pages/Settings";
import { Wakes } from "./pages/Wakes";
import { applyTheme, loadTheme } from "./theme";

applyTheme(loadTheme());

function App() {
  const [key, setKey] = useState(storedKey);
  if (!key) {
    return (
      <Connect
        onConnected={(k) => {
          storeKey(k);
          setKey(k);
        }}
      />
    );
  }
  const signOut = () => {
    storeKey(null);
    setKey(null);
  };
  return (
    <Routes>
      <Route element={<Layout onSignOut={signOut} />}>
        <Route index element={<Inbox />} />
        <Route path="inbox/:address" element={<Inbox />} />
        <Route path="rooms" element={<Rooms />} />
        <Route path="rooms/:room" element={<Rooms />} />
        <Route path="compose" element={<Compose />} />
        <Route path="channels" element={<Channels />} />
        <Route path="wakes" element={<Wakes />} />
        <Route path="settings" element={<Settings />} />
      </Route>
    </Routes>
  );
}

const root = document.getElementById("root");
if (root) {
  createRoot(root).render(
    <StrictMode>
      <BrowserRouter>
        <App />
      </BrowserRouter>
    </StrictMode>,
  );
}
