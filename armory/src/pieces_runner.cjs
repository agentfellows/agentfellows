// Runs one action of an Activepieces piece for agent-armory's adaptor
// (control-plane RFC 0070, step 5), inside the sandbox.
//
// It reads one job from its input, { module, action, auth, props }, runs
// the action and writes one line of JSON to its output: { "ok": answer }
// or { "error": message }. The sign-in it is given holds a stand-in
// token, never a key: the broker's proxy, the sandbox's only way out,
// puts the key in on the way to the service.
'use strict';

const answer = process.stdout.write.bind(process.stdout);
// A piece's own logs go to errors, so the output is the answer alone.
const toErrors = (...parts) => process.stderr.write(parts.map(String).join(' ') + '\n');
console.log = console.info = console.debug = console.warn = toErrors;

// What Activepieces' own engine offers a piece and this adaptor does not:
// a clear error when a piece reaches for it.
const notHere = (what) => () => {
  throw new Error(`${what} is not offered to a piece here`);
};

async function main() {
  let text = '';
  for await (const chunk of process.stdin) text += chunk;
  const job = JSON.parse(text);
  const exported = Object.values(require(job.module));
  const piece = exported.find((v) => v && typeof v.getAction === 'function');
  if (!piece) throw new Error('the package exports no piece');
  const action = piece.getAction(job.action);
  if (!action) throw new Error(`the piece has no action ${job.action}`);
  const kept = new Map();
  const context = {
    auth: job.auth,
    propsValue: job.props,
    executionType: 'BEGIN',
    // Kept for this call alone.
    store: {
      put: async (key, value) => (kept.set(key, value), value),
      get: async (key) => kept.get(key) ?? null,
      delete: async (key) => void kept.delete(key),
    },
    project: { id: 'fella', externalId: async () => undefined },
    flows: {
      list: async () => ({ data: [], next: null, previous: null }),
      current: { id: 'fella', version: { id: 'fella' } },
    },
    step: { name: job.action },
    connections: { get: notHere('another connection') },
    tags: { add: async () => {} },
    server: { apiUrl: '', publicUrl: '', token: '' },
    files: { write: notHere('saving a file'), upload: notHere('saving a file') },
    output: { update: async () => {} },
    run: {
      id: 'fella',
      canPause: false,
      stop: () => {},
      respond: () => {},
      pause: notHere('pausing a run'),
      createWaitpoint: notHere('waiting'),
      waitForWaitpoint: notHere('waiting'),
    },
    generateResumeUrl: notHere('resuming a run'),
  };
  const result = await action.run(context);
  answer(JSON.stringify({ ok: result === undefined ? null : result }) + '\n');
}

main().catch((e) => {
  answer(JSON.stringify({ error: String((e && e.message) || e) }) + '\n');
  process.exitCode = 1;
});
