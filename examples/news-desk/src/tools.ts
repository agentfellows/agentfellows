// The app's own tools, which fella-server calls as webhooks: posts.draft
// keeps a draft, and posts.publish publishes one. Each call is checked
// for the server's signature before anything is done; posts.publish is
// called only once a person has approved it.
//
// Drafts are kept in one JSON file, so a draft waiting for a person's
// approval is still there after the app restarts.

import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname } from "node:path";
import { verifyWebhook } from "@agentfellows/sdk";

export interface Draft {
  id: string;
  text: string;
  sources: string[];
  run_id: string;
  created_at: string;
  /** When it was published, and who approved it. */
  published_at: string | null;
  approved_by: string | null;
}

/** Where drafts are kept: `NEWS_DESK_DATA`, or `.data/drafts.json` beside the app. */
const file =
  process.env.NEWS_DESK_DATA ?? new URL("../.data/drafts.json", import.meta.url).pathname;

function load(): Draft[] {
  try {
    return JSON.parse(readFileSync(file, "utf8")) as Draft[];
  } catch {
    return [];
  }
}

function save(): void {
  mkdirSync(dirname(file), { recursive: true });
  writeFileSync(file, JSON.stringify(drafts, null, 2));
}

export const drafts: Draft[] = load();

/** A webhook call, as fella-server posts it. */
interface Call {
  tool: string;
  arguments: Record<string, unknown>;
  run_id: string;
  /** Set when the call is an approved proposal's. */
  proposal_id?: string;
  approved_by?: { kind: string; id: string };
}

/** What a tool answers: a status and a JSON body. */
type Answer = [number, unknown];

/** Handles a webhook call to `tool`, after checking its signature against `secret`. */
export async function handle(
  tool: string,
  secret: string,
  signature: string | undefined,
  body: string,
): Promise<Answer> {
  if (!(await verifyWebhook(secret, signature, body))) {
    return [401, { error: "the signature is not the server's" }];
  }
  const call = JSON.parse(body) as Call;
  switch (tool) {
    case "posts.draft": {
      const text = String(call.arguments.text ?? "").trim();
      if (text.length === 0 || text.length > 280) {
        return [400, { error: "a post is 1 to 280 characters" }];
      }
      const draft: Draft = {
        id: `d${drafts.length + 1}`,
        text,
        sources: (call.arguments.sources as string[] | undefined) ?? [],
        run_id: call.run_id,
        created_at: new Date().toISOString(),
        published_at: null,
        approved_by: null,
      };
      drafts.push(draft);
      save();
      return [200, { draft_id: draft.id }];
    }
    case "posts.publish": {
      const draft = drafts.find((d) => d.id === call.arguments.draft_id);
      if (!draft) {
        return [404, { error: `there is no draft ${String(call.arguments.draft_id)}` }];
      }
      // A delivery repeated after a crash publishes nothing twice.
      if (!draft.published_at) {
        draft.published_at = new Date().toISOString();
        draft.approved_by = call.approved_by?.id ?? null;
        save();
      }
      return [200, { published: true, draft_id: draft.id }];
    }
    default:
      return [404, { error: `no tool ${tool}` }];
  }
}
