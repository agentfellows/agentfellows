import { type FormEvent, useEffect, useState } from "react";
import { useNavigate, useParams } from "react-router";
import { api, type Delivery, type DeliveryState, type Message, type Recipient } from "../api";
import { EmptyState, ErrorLine, PageHead, StateTag } from "../components/ui";
import { firstLine, shortId, when } from "../format";
import { useApi } from "../useApi";

const filters: (DeliveryState | "all")[] = ["all", "delivered", "read", "acknowledged"];

// How often the inbox looks again, so new mail appears without a reload.
const REFRESH_MS = 5000;

// Every address's inbox, as the people running the agents see it: listing
// never marks mail read; only an agent's own fetch does.
export function Inbox() {
  const { address } = useParams();
  const navigate = useNavigate();
  const addresses = useApi(() => api.addresses());
  const [filter, setFilter] = useState<DeliveryState | "all">("all");
  const mail = useApi(() =>
    address ? api.inbox(address, filter === "all" ? undefined : filter) : Promise.resolve([]),
  );
  const [open, setOpen] = useState<string>();

  // biome-ignore lint/correctness/useExhaustiveDependencies: reload when the address or filter changes
  useEffect(() => {
    mail.reload();
    setOpen(undefined);
  }, [address, filter]);

  useEffect(() => {
    const timer = setInterval(() => {
      addresses.reload();
      mail.reload();
    }, REFRESH_MS);
    return () => clearInterval(timer);
  }, [addresses.reload, mail.reload]);

  const list = addresses.data ?? [];
  const selected = list.find((a) => a.address === address);

  return (
    <>
      <PageHead
        title="Inbox"
        lede="Every address's mail and where each delivery stands. Watching here never marks mail read."
      />
      <ErrorLine error={addresses.error} />
      {list.length === 0 && !addresses.loading ? (
        <EmptyState
          title="No addresses yet"
          body="Create addresses on the Channels page, or with agent-post address add, and their mail appears here."
        />
      ) : (
        <div className="mailroom">
          <section className="pane" aria-label="Addresses">
            <div className="pane-head">Addresses</div>
            <div className="pane-body">
              {list.map((a) => (
                <button
                  type="button"
                  key={a.address}
                  className={`pick${a.address === address ? " active" : ""}`}
                  onClick={() => navigate(`/inbox/${encodeURIComponent(a.address)}`)}
                >
                  <span>{a.address}</span>
                  <span
                    className="count"
                    title={`${a.unread} new, ${a.unacknowledged} not acknowledged`}
                  >
                    {a.unread > 0 ? a.unread : ""}
                  </span>
                </button>
              ))}
            </div>
          </section>

          <section className="pane" aria-label="Mail">
            <div className="pane-head">
              <span>
                {selected
                  ? `${selected.address}: ${selected.unread} new, ${selected.unacknowledged} open`
                  : "Choose an address"}
              </span>
              <select
                className="input"
                style={{ minWidth: 0 }}
                value={filter}
                onChange={(e) => setFilter(e.target.value as DeliveryState | "all")}
                aria-label="Show"
              >
                {filters.map((f) => (
                  <option key={f} value={f}>
                    {f}
                  </option>
                ))}
              </select>
            </div>
            <div className="pane-body">
              <ErrorLine error={mail.error} />
              {address && (mail.data ?? []).length === 0 && !mail.loading && (
                <p className="mono-muted" style={{ padding: 14 }}>
                  Nothing here.
                </p>
              )}
              {(mail.data ?? [])
                .slice()
                .reverse()
                .map((d) => (
                  <MailRow
                    key={d.message.id}
                    d={d}
                    active={d.message.id === open}
                    onOpen={setOpen}
                  />
                ))}
            </div>
          </section>

          <section className="pane" aria-label="Message">
            {open && address ? (
              <MessageView
                id={open}
                viewer={address}
                onChanged={() => {
                  mail.reload();
                  addresses.reload();
                }}
                onOpen={setOpen}
              />
            ) : (
              <div className="pane-head">No message open</div>
            )}
          </section>
        </div>
      )}
    </>
  );
}

function MailRow({
  d,
  active,
  onOpen,
}: {
  d: Delivery;
  active: boolean;
  onOpen: (id: string) => void;
}) {
  const m = d.message;
  return (
    <button
      type="button"
      className={`mail${active ? " active" : ""}${d.state === "delivered" ? "" : " seen"}`}
      onClick={() => onOpen(m.id)}
    >
      <span className={`dot ${d.state}`} title={d.state} />
      <span className="who">
        {m.sender}
        {(m.to_channel || m.room) && (
          <span className="mono-muted"> → {m.room ? `room ${m.room}` : m.recipient}</span>
        )}
        <span className="mono-muted"> · {m.kind}</span>
      </span>
      <span className="at">{when(m.accepted_at)}</span>
      <span className="gist">{firstLine(m.body)}</span>
    </button>
  );
}

// One message: its envelope, body, deliveries and thread. The person can
// acknowledge it for the address being viewed, or reply as that address.
function MessageView({
  id,
  viewer,
  onChanged,
  onOpen,
}: {
  id: string;
  viewer: string;
  onChanged: () => void;
  onOpen: (id: string) => void;
}) {
  const detail = useApi(() => api.message(id));
  const thread = useApi(() =>
    detail.data ? api.thread(detail.data.message.thread) : Promise.resolve<Message[]>([]),
  );
  const [error, setError] = useState<string>();

  // biome-ignore lint/correctness/useExhaustiveDependencies: reload when another message opens
  useEffect(() => {
    detail.reload();
    setError(undefined);
  }, [id]);
  // biome-ignore lint/correctness/useExhaustiveDependencies: the thread follows the message
  useEffect(() => {
    thread.reload();
  }, [detail.data?.message.thread]);

  if (detail.error) return <ErrorLine error={detail.error} />;
  if (!detail.data) return <div className="pane-head">Loading…</div>;
  const { message: m, deliveries } = detail.data;
  const mine = deliveries.find((d) => d.address === viewer);

  const acknowledge = async () => {
    try {
      await api.ack(viewer, [m.id]);
      detail.reload();
      onChanged();
    } catch (e) {
      setError((e as Error).message);
    }
  };

  return (
    <>
      <div className="pane-head">
        <span title={m.id}>{shortId(m.id)}</span>
        {mine && mine.state !== "acknowledged" && (
          <button type="button" className="btn" onClick={acknowledge}>
            Acknowledge for {viewer}
          </button>
        )}
      </div>
      <div className="pane-body">
        <ErrorLine error={error} />
        <dl className="envelope">
          <dt>from</dt>
          <dd>{m.sender}</dd>
          <dt>to</dt>
          <dd>
            {m.recipient} {m.to_channel && <span className="tag">channel</span>}
          </dd>
          <dt>kind</dt>
          <dd>{m.kind}</dd>
          <dt>thread</dt>
          <dd title={m.thread}>{shortId(m.thread)}</dd>
          <dt>hops</dt>
          <dd>{m.hops}</dd>
          <dt>accepted</dt>
          <dd>{when(m.accepted_at)}</dd>
          {m.labels && (
            <>
              <dt>labels</dt>
              <dd>
                <pre className="labels">{JSON.stringify(m.labels, null, 2)}</pre>
              </dd>
            </>
          )}
        </dl>
        {/* A body is untrusted text: React renders it as text, never as HTML. */}
        <div className="body">{m.body}</div>
        <div className="section-label">Deliveries</div>
        <Deliveries list={deliveries} />
        <Reply message={m} as={viewer} onSent={onChanged} onThread={() => thread.reload()} />
        <div className="section-label">Thread</div>
        {(thread.data ?? []).map((t) => (
          <button
            type="button"
            key={t.id}
            className={`thread-item pick${t.id === m.id ? " current active" : ""}`}
            onClick={() => onOpen(t.id)}
          >
            <span>
              <span className="meta">
                {when(t.accepted_at)} · {t.sender} → {t.recipient} ·{" "}
              </span>
              {firstLine(t.body, 60)}
            </span>
          </button>
        ))}
      </div>
    </>
  );
}

function Deliveries({ list }: { list: Recipient[] }) {
  return (
    <table>
      <thead>
        <tr>
          <th>To</th>
          <th>State</th>
          <th>Read</th>
          <th>Acknowledged</th>
        </tr>
      </thead>
      <tbody>
        {list.map((d) => (
          <tr key={d.address}>
            <td>{d.address}</td>
            <td>
              <StateTag state={d.state} />
            </td>
            <td className="time">{when(d.read_at)}</td>
            <td className="time">{when(d.acknowledged_at)}</td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

// Answers a message as the address being viewed, in its thread: a person
// stepping into the conversation.
function Reply({
  message,
  as,
  onSent,
  onThread,
}: {
  message: Message;
  as: string;
  onSent: () => void;
  onThread: () => void;
}) {
  const [body, setBody] = useState("");
  const [status, setStatus] = useState<string>();
  const to = message.sender === as ? message.recipient : message.sender;

  const send = async (e: FormEvent) => {
    e.preventDefault();
    try {
      await api.send({ sender: as, recipient: to, kind: "reply", body, in_reply_to: message.id });
      setBody("");
      setStatus(`Sent to ${to}.`);
      onSent();
      onThread();
    } catch (err) {
      setStatus((err as Error).message);
    }
  };

  return (
    <form onSubmit={send} style={{ padding: 14, display: "flex", flexDirection: "column", gap: 8 }}>
      <textarea
        className="input"
        rows={3}
        placeholder={`Reply as ${as} to ${to}`}
        value={body}
        onChange={(e) => setBody(e.target.value)}
        aria-label="Reply"
      />
      <div className="form-row">
        <button type="submit" className="btn" disabled={!body.trim()}>
          Reply as {as}
        </button>
        {status && <span className="mono-muted">{status}</span>}
      </div>
    </form>
  );
}
