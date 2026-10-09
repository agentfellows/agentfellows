import { type FormEvent, useState } from "react";
import { api } from "../api";
import { EmptyState, ErrorLine, PageHead } from "../components/ui";
import { when } from "../format";
import { useApi } from "../useApi";

// Addresses and channels: who can be written to. Needs a namespace key.
export function Channels() {
  const addresses = useApi(() => api.addresses());
  const channels = useApi(() => api.channels());
  const [error, setError] = useState<string>();

  const run = async (action: () => Promise<unknown>) => {
    setError(undefined);
    try {
      await action();
      addresses.reload();
      channels.reload();
    } catch (e) {
      setError((e as Error).message);
    }
  };

  const names = (addresses.data ?? []).map((a) => a.address);

  return (
    <>
      <PageHead
        title="Channels"
        lede="Addresses, and channels: a message to a channel reaches every member but its sender."
      />
      <ErrorLine error={error ?? addresses.error ?? channels.error} />
      <div className="two-col">
        <div className="panel">
          <div className="panel-head">
            <h2>Addresses</h2>
            <NameForm label="New address" onSubmit={(n) => run(() => api.putAddress(n))} />
          </div>
          <table>
            <thead>
              <tr>
                <th>Address</th>
                <th className="num">New</th>
                <th className="num">Open</th>
                <th>Since</th>
              </tr>
            </thead>
            <tbody>
              {(addresses.data ?? []).map((a) => (
                <tr key={a.address}>
                  <td>{a.address}</td>
                  <td className="num">{a.unread}</td>
                  <td className="num">{a.unacknowledged}</td>
                  <td className="time">{when(a.created_at)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>

        <div className="panel">
          <div className="panel-head">
            <h2>Channels</h2>
            <NameForm label="New channel" onSubmit={(n) => run(() => api.putChannel(n))} />
          </div>
          {(channels.data ?? []).length === 0 ? (
            <div className="panel-body">
              <EmptyState
                title="No channels"
                body="A channel is a named list of addresses. Create one, then add members."
              />
            </div>
          ) : (
            (channels.data ?? []).map((c) => (
              <div
                key={c.name}
                className="panel-body"
                style={{ borderBottom: "1px solid var(--border)" }}
              >
                <div className="form-row" style={{ justifyContent: "space-between" }}>
                  <strong>{c.name}</strong>
                  <select
                    className="input"
                    style={{ minWidth: 0 }}
                    value=""
                    onChange={(e) =>
                      e.target.value && run(() => api.addMember(c.name, e.target.value))
                    }
                    aria-label={`Add a member to ${c.name}`}
                  >
                    <option value="">Add a member</option>
                    {names
                      .filter((n) => !c.members.includes(n))
                      .map((n) => (
                        <option key={n}>{n}</option>
                      ))}
                  </select>
                </div>
                <div className="form-row" style={{ marginTop: 8 }}>
                  {c.members.length === 0 && <span className="mono-muted">No members.</span>}
                  {c.members.map((m) => (
                    <span key={m} className="tag">
                      {m}{" "}
                      <button
                        type="button"
                        className="btn"
                        style={{ padding: "0 4px", border: 0 }}
                        onClick={() => run(() => api.removeMember(c.name, m))}
                        aria-label={`Remove ${m} from ${c.name}`}
                      >
                        ×
                      </button>
                    </span>
                  ))}
                </div>
              </div>
            ))
          )}
        </div>
      </div>
    </>
  );
}

function NameForm({
  label,
  onSubmit,
}: {
  label: string;
  onSubmit: (name: string) => Promise<unknown>;
}) {
  const [name, setName] = useState("");
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    await onSubmit(name.trim());
    setName("");
  };
  return (
    <form className="form-row" onSubmit={submit}>
      <input
        className="input"
        style={{ minWidth: 160 }}
        placeholder={label}
        value={name}
        onChange={(e) => setName(e.target.value)}
        aria-label={label}
      />
      <button type="submit" className="btn" disabled={!name.trim()}>
        Add
      </button>
    </form>
  );
}
