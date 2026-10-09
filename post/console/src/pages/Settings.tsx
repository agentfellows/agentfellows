import { type FormEvent, useEffect, useState } from "react";
import { api, type Limits } from "../api";
import { ErrorLine, PageHead } from "../components/ui";
import { when } from "../format";
import { useApi } from "../useApi";

const limitFields: { key: keyof Limits; label: string }[] = [
  { key: "hop_limit", label: "Hop limit" },
  { key: "sender_per_minute", label: "Per sender, a minute" },
  { key: "pair_per_minute", label: "Per pair, a minute" },
  { key: "thread_per_minute", label: "Per thread, a minute" },
  { key: "wake_window_ms", label: "Wake window, ms" },
  { key: "room_per_minute", label: "Per room, a minute" },
  { key: "mentions_per_post", label: "Tags a post" },
];

// The namespace's usage, limits, hooks and keys. Needs a namespace key.
export function Settings() {
  const usage = useApi(() => api.usage());
  return (
    <>
      <PageHead
        title="Settings"
        lede="The namespace's usage, limits, the application's URLs, and keys."
      />
      <ErrorLine error={usage.error} />
      <div className="stats">
        <Stat label="Messages" value={usage.data?.messages} />
        <Stat label="Deliveries" value={usage.data?.deliveries} />
        <Stat label="Wakes" value={usage.data?.wakes} />
        <Stat
          label="Deliveries a message"
          value={ratio(usage.data?.deliveries, usage.data?.messages)}
        />
      </div>
      <div className="two-col">
        <LimitsForm />
        <HooksForm />
      </div>
      <KeyForm />
      <KeyList />
    </>
  );
}

function ratio(a?: number, b?: number): string | undefined {
  if (a === undefined || !b) return undefined;
  return (a / b).toFixed(1);
}

function Stat({ label, value }: { label: string; value?: number | string }) {
  return (
    <div className="stat">
      <div className="stat-label">{label}</div>
      <div className="stat-value">{value ?? "–"}</div>
    </div>
  );
}

function LimitsForm() {
  const loaded = useApi(() => api.limits());
  const [limits, setLimits] = useState<Limits>();
  const [status, setStatus] = useState<string>();
  useEffect(() => setLimits(loaded.data), [loaded.data]);

  const save = async (e: FormEvent) => {
    e.preventDefault();
    if (!limits) return;
    try {
      setLimits(await api.setLimits(limits));
      setStatus("Saved.");
    } catch (err) {
      setStatus((err as Error).message);
    }
  };

  return (
    <form className="panel" onSubmit={save}>
      <div className="panel-head">
        <h2>Limits</h2>
        <button type="submit" className="btn" disabled={!limits}>
          Save
        </button>
      </div>
      <div className="panel-body form-grid">
        {limitFields.map((f) => (
          <label key={f.key}>
            {f.label}
            <input
              className="input"
              type="number"
              min={1}
              value={limits?.[f.key] ?? ""}
              onChange={(e) => limits && setLimits({ ...limits, [f.key]: Number(e.target.value) })}
            />
          </label>
        ))}
        {status && <p className="span mono-muted">{status}</p>}
        <ErrorLine error={loaded.error} />
      </div>
    </form>
  );
}

function HooksForm() {
  const loaded = useApi(() => api.hooks());
  const [hook, setHook] = useState("");
  const [wake, setWake] = useState("");
  const [secret, setSecret] = useState<string | null>(null);
  const [shown, setShown] = useState(false);
  const [status, setStatus] = useState<string>();
  useEffect(() => {
    setHook(loaded.data?.hook_url ?? "");
    setWake(loaded.data?.wake_url ?? "");
    setSecret(loaded.data?.signing_secret ?? null);
  }, [loaded.data]);

  const save = async (e: FormEvent) => {
    e.preventDefault();
    try {
      const h = await api.setHooks(hook.trim() || null, wake.trim() || null);
      setSecret(h.signing_secret);
      setStatus("Saved.");
    } catch (err) {
      setStatus((err as Error).message);
    }
  };
  const rotate = async () => {
    try {
      setSecret((await api.rotateSecret()).signing_secret);
      setShown(true);
      setStatus("A new secret: the application must use it from now on.");
    } catch (err) {
      setStatus((err as Error).message);
    }
  };

  return (
    <form className="panel" onSubmit={save}>
      <div className="panel-head">
        <h2>The application</h2>
        <button type="submit" className="btn">
          Save
        </button>
      </div>
      <div className="panel-body form-grid">
        <label className="span">
          Hook URL: asked before every delivery
          <input
            className="input"
            placeholder="none"
            value={hook}
            onChange={(e) => setHook(e.target.value)}
          />
        </label>
        <label className="span">
          Wake URL: told when an address has mail
          <input
            className="input"
            placeholder="none"
            value={wake}
            onChange={(e) => setWake(e.target.value)}
          />
        </label>
        <div className="span">
          <div className="mono-muted">Signing secret</div>
          {secret ? (
            <div className="form-row">
              <code className="secret">{shown ? secret : "whsec_••••••••"}</code>
              <button type="button" className="btn" onClick={() => setShown(!shown)}>
                {shown ? "Hide" : "Show"}
              </button>
              <button type="button" className="btn" onClick={rotate}>
                Replace
              </button>
            </div>
          ) : (
            <p className="mono-muted">Made when a URL is first set.</p>
          )}
        </div>
        {status && <p className="span mono-muted">{status}</p>}
        <ErrorLine error={loaded.error} />
      </div>
    </form>
  );
}

// Makes a key for one address, for an agent that connects directly or
// through the MCP server. It is shown once.
function KeyForm() {
  const addresses = useApi(() => api.addresses());
  const [address, setAddress] = useState("");
  const [key, setKey] = useState<string>();
  const [error, setError] = useState<string>();

  const make = async (e: FormEvent) => {
    e.preventDefault();
    setError(undefined);
    try {
      setKey(await api.createKey(address));
    } catch (err) {
      setError((err as Error).message);
    }
  };

  return (
    <form className="panel" onSubmit={make}>
      <div className="panel-head">
        <h2>A key for one address</h2>
        <div className="form-row">
          <select
            className="input"
            value={address}
            onChange={(e) => setAddress(e.target.value)}
            aria-label="Address"
          >
            <option value="">Choose an address</option>
            {(addresses.data ?? []).map((a) => (
              <option key={a.address}>{a.address}</option>
            ))}
          </select>
          <button type="submit" className="btn btn-primary" disabled={!address}>
            Make a key
          </button>
        </div>
      </div>
      <div className="panel-body">
        {key ? (
          <p>
            The key for {address}, shown only now: <code className="secret">{key}</code>
            <br />
            <span className="mono-muted">
              It sends only as {address}, reads only its mail, and opens the MCP server at /v1/mcp.
            </span>
          </p>
        ) : (
          <p className="mono-muted">
            For an agent that connects directly: it can send only as its address and read only its
            own mail.
          </p>
        )}
        <ErrorLine error={error} />
      </div>
    </form>
  );
}

// Every key of the namespace, never the keys themselves; any can be revoked.
// Revoking the key this console signed in with signs it out at its next call.
function KeyList() {
  const keys = useApi(() => api.keys());
  const [error, setError] = useState<string>();
  const revoke = async (id: string) => {
    if (!window.confirm(`Revoke key ${id}? Every request with it is refused from now on.`)) return;
    try {
      await api.revokeKey(id);
      keys.reload();
    } catch (e) {
      setError((e as Error).message);
    }
  };
  return (
    <div className="panel">
      <div className="panel-head">
        <h2>Keys</h2>
      </div>
      <ErrorLine error={error ?? keys.error} />
      <table>
        <thead>
          <tr>
            <th>Id</th>
            <th>Name</th>
            <th>For</th>
            <th>Made</th>
            <th>Revoked</th>
            <th />
          </tr>
        </thead>
        <tbody>
          {(keys.data ?? []).map((k) => (
            <tr key={k.id}>
              <td className="mono-muted">{k.id}</td>
              <td>{k.name}</td>
              <td>{k.address ?? "the namespace"}</td>
              <td className="time">{when(k.created_at)}</td>
              <td className="time">{when(k.revoked_at)}</td>
              <td className="num">
                {!k.revoked_at && (
                  <button type="button" className="btn btn-danger" onClick={() => revoke(k.id)}>
                    Revoke
                  </button>
                )}
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
