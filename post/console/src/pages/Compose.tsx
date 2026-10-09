import { type FormEvent, useState } from "react";
import { Link } from "react-router";
import { api } from "../api";
import { ErrorLine, PageHead } from "../components/ui";
import { useApi } from "../useApi";

// Sends a message as one of the namespace's addresses, to an address or a
// channel. Every rule applies as to any sender: limits and the hook.
export function Compose() {
  const addresses = useApi(() => api.addresses());
  const channels = useApi(() => api.channels());
  const [sender, setSender] = useState("");
  const [recipient, setRecipient] = useState("");
  const [kind, setKind] = useState("note");
  const [thread, setThread] = useState("");
  const [body, setBody] = useState("");
  const [error, setError] = useState<string>();
  const [sent, setSent] = useState<{ id: string; to: string }>();

  const names = (addresses.data ?? []).map((a) => a.address);
  const targets = [...names, ...(channels.data ?? []).map((c) => c.name)];

  const send = async (e: FormEvent) => {
    e.preventDefault();
    setError(undefined);
    setSent(undefined);
    try {
      const r = await api.send({
        sender,
        recipient,
        kind: kind.trim() || "note",
        body,
        thread: thread.trim() || undefined,
      });
      setSent({ id: r.message.id, to: recipient });
      setBody("");
    } catch (err) {
      setError((err as Error).message);
    }
  };

  return (
    <>
      <PageHead
        title="Compose"
        lede="Send as an address. Limits and the application's hook apply as to any sender."
      />
      <form className="panel panel-body form-grid" onSubmit={send}>
        <label>
          From
          <select className="input" value={sender} onChange={(e) => setSender(e.target.value)}>
            <option value="">Choose an address</option>
            {names.map((n) => (
              <option key={n}>{n}</option>
            ))}
          </select>
        </label>
        <label>
          To (an address or a channel)
          <input
            className="input"
            list="targets"
            value={recipient}
            onChange={(e) => setRecipient(e.target.value)}
          />
          <datalist id="targets">
            {targets.map((t) => (
              <option key={t} value={t} />
            ))}
          </datalist>
        </label>
        <label>
          Kind
          <input className="input" value={kind} onChange={(e) => setKind(e.target.value)} />
        </label>
        <label>
          Thread (optional)
          <input
            className="input"
            placeholder="a new thread if empty"
            value={thread}
            onChange={(e) => setThread(e.target.value)}
          />
        </label>
        <label className="span">
          Message
          <textarea
            className="input"
            rows={8}
            value={body}
            onChange={(e) => setBody(e.target.value)}
          />
        </label>
        <div className="span form-row">
          <button
            type="submit"
            className="btn btn-primary"
            disabled={!sender || !recipient || !body.trim()}
          >
            Send
          </button>
          {sent && (
            <span className="mono-muted">
              Sent to {sent.to}.{" "}
              <Link to={`/inbox/${encodeURIComponent(sender)}`}>Back to the inbox</Link>
            </span>
          )}
        </div>
        <div className="span">
          <ErrorLine error={error} />
        </div>
      </form>
    </>
  );
}
