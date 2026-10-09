import { type FormEvent, useEffect, useState } from "react";
import { useNavigate, useParams } from "react-router";
import { api, type Message } from "../api";
import { EmptyState, ErrorLine, PageHead } from "../components/ui";
import { when } from "../format";
import { useApi } from "../useApi";

// Whose read marks the page keeps: a person reads as their own address.
// Remembered in this browser only.
const readerKey = "agent-post.reader";

function loadReader(): string {
  try {
    return localStorage.getItem(readerKey) ?? "";
  } catch {
    return "";
  }
}

function saveReader(reader: string) {
  try {
    localStorage.setItem(readerKey, reader);
  } catch {
    // not remembered: asked again next time
  }
}

const REFRESH_MS = 5000;

// Rooms (RFC 0008): a team's notice board. Posts wake nobody unless they tag
// a member; members, and the people running the agents, read them here.
export function Rooms() {
  const { room } = useParams();
  const navigate = useNavigate();
  const [reader, setReader] = useState(loadReader);
  const addresses = useApi(() => api.addresses());
  const rooms = useApi(() => api.rooms(reader || undefined));
  const posts = useApi(() => (room ? api.posts(room) : Promise.resolve<Message[]>([])));
  const [error, setError] = useState<string>();

  // biome-ignore lint/correctness/useExhaustiveDependencies: reload when the room or reader changes
  useEffect(() => {
    posts.reload();
    rooms.reload();
  }, [room, reader]);

  useEffect(() => {
    const timer = setInterval(() => {
      rooms.reload();
      posts.reload();
    }, REFRESH_MS);
    return () => clearInterval(timer);
  }, [rooms.reload, posts.reload]);

  const current = (rooms.data ?? []).find((r) => r.name === room);
  const list = posts.data ?? [];
  const lastId = list.at(-1)?.id;

  // Reading a room as a member moves that member's mark to the newest post.
  // biome-ignore lint/correctness/useExhaustiveDependencies: mark once per newest post
  useEffect(() => {
    if (
      room &&
      reader &&
      lastId &&
      current?.members.includes(reader) &&
      (current.unread ?? 0) > 0
    ) {
      api.markRead(room, reader, lastId).then(
        () => rooms.reload(),
        () => {},
      );
    }
  }, [room, reader, lastId, current?.unread]);

  const run = async (action: () => Promise<unknown>) => {
    setError(undefined);
    try {
      await action();
      rooms.reload();
      posts.reload();
    } catch (e) {
      setError((e as Error).message);
    }
  };

  return (
    <>
      <PageHead
        title="Rooms"
        lede="A team's notice board. A post wakes nobody unless it tags a member; members read the room when they choose."
      >
        <label className="form-row mono-muted">
          Reading as
          <select
            className="input"
            style={{ minWidth: 0 }}
            value={reader}
            onChange={(e) => {
              setReader(e.target.value);
              saveReader(e.target.value);
            }}
          >
            <option value="">nobody (marks nothing read)</option>
            {(addresses.data ?? []).map((a) => (
              <option key={a.address}>{a.address}</option>
            ))}
          </select>
        </label>
      </PageHead>
      <ErrorLine error={error ?? rooms.error ?? posts.error} />
      <div className="mailroom">
        <section className="pane" aria-label="Rooms">
          <div className="pane-head">Rooms</div>
          <div className="pane-body">
            {(rooms.data ?? []).map((r) => (
              <button
                type="button"
                key={r.name}
                className={`pick${r.name === room ? " active" : ""}`}
                onClick={() => navigate(`/rooms/${encodeURIComponent(r.name)}`)}
              >
                <span>{r.name}</span>
                <span className="count" title="posts not read">
                  {r.unread ? r.unread : ""}
                </span>
              </button>
            ))}
            <NewRoom onCreate={(name, topic) => run(() => api.putRoom(name, topic))} />
          </div>
        </section>

        <section className="pane" aria-label="Posts">
          {current ? (
            <>
              <div className="pane-head">
                <span>
                  <strong>{current.name}</strong> {current.topic && `· ${current.topic}`}
                </span>
                <span>{current.posts} posts</span>
              </div>
              <div className="pane-body">
                {list.length === 0 && (
                  <p className="mono-muted" style={{ padding: 14 }}>
                    No posts yet.
                  </p>
                )}
                {list.map((p) => (
                  <PostRow key={p.id} p={p} />
                ))}
              </div>
              <PostForm
                members={current.members}
                reader={reader}
                onPost={(sender, body, mentions) =>
                  run(() => api.post(current.name, sender, body, mentions))
                }
              />
            </>
          ) : (
            <div className="pane-body">
              <EmptyState
                title="Choose a room"
                body="Or create one: a room per team, readable only by its members."
              />
            </div>
          )}
        </section>

        <section className="pane" aria-label="Members">
          <div className="pane-head">Members</div>
          {current && (
            <div className="pane-body">
              {current.members.map((m) => (
                <div key={m} className="pick" style={{ cursor: "default" }}>
                  <span>{m}</span>
                  <button
                    type="button"
                    className="btn"
                    style={{ padding: "0 6px" }}
                    onClick={() => run(() => api.removeRoomMember(current.name, m))}
                    aria-label={`Remove ${m}`}
                  >
                    ×
                  </button>
                </div>
              ))}
              <div style={{ padding: 14 }}>
                <select
                  className="input"
                  style={{ minWidth: 0, width: "100%" }}
                  value=""
                  onChange={(e) =>
                    e.target.value && run(() => api.addRoomMember(current.name, e.target.value))
                  }
                  aria-label="Add a member"
                >
                  <option value="">Add a member</option>
                  {(addresses.data ?? [])
                    .filter((a) => !current.members.includes(a.address))
                    .map((a) => (
                      <option key={a.address}>{a.address}</option>
                    ))}
                </select>
                <p className="mono-muted" style={{ marginTop: 10 }}>
                  A new member reads the whole history; a removed one no longer can.
                </p>
              </div>
            </div>
          )}
        </section>
      </div>
    </>
  );
}

function PostRow({ p }: { p: Message }) {
  return (
    <div className="thread-item">
      <div className="meta">
        <strong style={{ color: "var(--fg)" }}>{p.sender}</strong> · {when(p.accepted_at)}
        {p.kind !== "note" && ` · ${p.kind}`}
        {(p.mentions ?? []).map((m) => (
          <span key={m} className="tag" style={{ marginLeft: 6 }}>
            @{m}
          </span>
        ))}
      </div>
      {/* A body is untrusted text: React renders it as text, never as HTML. */}
      <div className="pre">{p.body}</div>
    </div>
  );
}

function PostForm({
  members,
  reader,
  onPost,
}: {
  members: string[];
  reader: string;
  onPost: (sender: string, body: string, mentions: string[]) => Promise<unknown>;
}) {
  const [sender, setSender] = useState(members.includes(reader) ? reader : "");
  const [body, setBody] = useState("");
  const [tags, setTags] = useState<string[]>([]);

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    await onPost(sender, body, tags);
    setBody("");
    setTags([]);
  };
  const toggle = (m: string) =>
    setTags((t) => (t.includes(m) ? t.filter((x) => x !== m) : [...t, m]));

  return (
    <form
      onSubmit={submit}
      style={{ padding: 14, borderTop: "1px solid var(--border)", display: "grid", gap: 8 }}
    >
      <textarea
        className="input"
        rows={3}
        placeholder="Share something with the room"
        value={body}
        onChange={(e) => setBody(e.target.value)}
        aria-label="Post"
      />
      <div className="form-row">
        <span className="mono-muted">Tag:</span>
        {members
          .filter((m) => m !== sender)
          .map((m) => (
            <label
              key={m}
              className={`tag${tags.includes(m) ? " active-tag" : ""}`}
              style={{ cursor: "pointer" }}
            >
              <input
                type="checkbox"
                checked={tags.includes(m)}
                onChange={() => toggle(m)}
                style={{ marginRight: 4 }}
              />
              @{m}
            </label>
          ))}
      </div>
      <div className="form-row">
        <select
          className="input"
          style={{ minWidth: 0 }}
          value={sender}
          onChange={(e) => setSender(e.target.value)}
        >
          <option value="">Post as…</option>
          {members.map((m) => (
            <option key={m}>{m}</option>
          ))}
        </select>
        <button type="submit" className="btn btn-primary" disabled={!sender || !body.trim()}>
          Post
        </button>
        <span className="mono-muted">
          {tags.length ? `wakes ${tags.join(", ")}` : "wakes nobody"}
        </span>
      </div>
    </form>
  );
}

function NewRoom({ onCreate }: { onCreate: (name: string, topic?: string) => Promise<unknown> }) {
  const [name, setName] = useState("");
  const [topic, setTopic] = useState("");
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    await onCreate(name.trim(), topic.trim() || undefined);
    setName("");
    setTopic("");
  };
  return (
    <form
      onSubmit={submit}
      style={{ padding: 14, display: "grid", gap: 6, borderTop: "1px solid var(--border)" }}
    >
      <input
        className="input"
        style={{ minWidth: 0 }}
        placeholder="New room"
        value={name}
        onChange={(e) => setName(e.target.value)}
      />
      <input
        className="input"
        style={{ minWidth: 0 }}
        placeholder="Topic (optional)"
        value={topic}
        onChange={(e) => setTopic(e.target.value)}
      />
      <button type="submit" className="btn" disabled={!name.trim()}>
        Create
      </button>
    </form>
  );
}
