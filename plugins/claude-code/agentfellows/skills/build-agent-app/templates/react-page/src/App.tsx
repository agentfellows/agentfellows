// The page: a box to ask the agent, and each run as it goes, with what
// waits for a person. It calls only the app's server, under /api.

import { type FormEvent, useEffect, useRef, useState } from "react";

/** A run as the server's GET /api/runs/:id answers it. */
interface RunView {
  id: string;
  status: "queued" | "running" | "ended";
  outcome: string | null;
  reason: string | null;
  answer: string | null;
  cost_usd: number;
  waiting: { id: string; tool: string; arguments: unknown }[];
  console_url: string;
}

interface Item {
  task: string;
  run: RunView | null;
  error: string | null;
}

// FILL IN: the app's name and a line saying what the agent does.
const TITLE = "FILL IN";
const SUBTITLE = "FILL IN";

export function App() {
  const [items, setItems] = useState<Item[]>([]);
  const [task, setTask] = useState("");
  const end = useRef<HTMLDivElement>(null);

  // A block body: an effect may return only a clean-up function.
  useEffect(() => {
    end.current?.scrollIntoView({ behavior: "smooth" });
  }, [items]);

  function update(index: number, change: Partial<Item>) {
    setItems((all) => all.map((item, i) => (i === index ? { ...item, ...change } : item)));
  }

  async function ask(event: FormEvent) {
    event.preventDefault();
    const text = task.trim();
    if (!text) return;
    setTask("");
    const index = items.length;
    setItems((all) => [...all, { task: text, run: null, error: null }]);
    try {
      const started = await fetch("/api/runs", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ task: text }),
      });
      if (!started.ok) throw new Error((await started.json()).error ?? started.statusText);
      const { id } = (await started.json()) as { id: string };
      // Follow the run once a second until it ends.
      for (;;) {
        const run = (await (await fetch(`/api/runs/${id}`)).json()) as RunView;
        update(index, { run });
        if (run.status === "ended") break;
        await new Promise((done) => setTimeout(done, 1000));
      }
    } catch (e) {
      update(index, { error: e instanceof Error ? e.message : String(e) });
    }
  }

  return (
    <main>
      <header>
        <h1>{TITLE}</h1>
        <p>{SUBTITLE}</p>
      </header>
      <section className="items">
        {items.map((item, i) => (
          <article key={i}>
            <p className="task">{item.task}</p>
            <Result item={item} />
          </article>
        ))}
        <div ref={end} />
      </section>
      <form onSubmit={ask}>
        <input value={task} onChange={(e) => setTask(e.target.value)} placeholder="Ask the agent" />
        <button type="submit" disabled={!task.trim()}>
          Send
        </button>
      </form>
    </main>
  );
}

function Result({ item }: { item: Item }) {
  if (item.error) return <p className="error">{item.error}</p>;
  const run = item.run;
  if (!run || run.status !== "ended") {
    return (
      <div className="working">
        <p>Working…</p>
        {run?.waiting.map((w) => (
          <p key={w.id} className="waiting">
            Waiting for a person to approve <code>{w.tool}</code>.{" "}
            <a href={run.console_url} target="_blank" rel="noreferrer">
              Decide in the console
            </a>
          </p>
        ))}
      </div>
    );
  }
  if (run.outcome !== "done") {
    return <p className="error">The run ended {run.outcome}: {run.reason}</p>;
  }
  return (
    <div className="answer">
      <p>{run.answer || "The agent answered nothing."}</p>
      <p className="meta">
        ${run.cost_usd.toFixed(3)} ·{" "}
        <a href={run.console_url} target="_blank" rel="noreferrer">
          See the run in the console
        </a>
      </p>
    </div>
  );
}
