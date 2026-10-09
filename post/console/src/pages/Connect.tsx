import { type FormEvent, useState } from "react";
import { api } from "../api";
import { ErrorLine } from "../components/ui";

// Asks for a key once, checks it, and keeps it in this browser (RFC 0007).
export function Connect({ onConnected }: { onConnected: (key: string) => void }) {
  const [key, setKey] = useState("");
  const [error, setError] = useState<string>();
  const [busy, setBusy] = useState(false);

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setError(undefined);
    try {
      await api.check(key.trim());
      onConnected(key.trim());
    } catch (err) {
      setError((err as Error).message);
    } finally {
      setBusy(false);
    }
  };

  return (
    <form className="setup" onSubmit={submit}>
      <h1>agent-post</h1>
      <p>
        Paste a key to open the console. <code>agent-post init</code> printed one; a namespace key
        shows every inbox, a key for one address shows that address's mail.
      </p>
      <input
        className="input"
        type="password"
        autoComplete="off"
        placeholder="ap_…"
        value={key}
        onChange={(e) => setKey(e.target.value)}
        aria-label="Key"
      />
      <div className="form-row">
        <button type="submit" className="btn btn-primary" disabled={busy || !key.trim()}>
          Open the console
        </button>
      </div>
      <ErrorLine error={error} />
    </form>
  );
}
