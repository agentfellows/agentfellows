# RFC 0072: A project's files in a bucket

**Status:** Accepted, 2026-12-19: one bucket per project; the live run on Cloudflare R2 first. Built: steps 1 and 2, and the live run on Cloudflare R2 on 2026-12-19. Builds on [RFC 0023](0023-a-projects-files.md) (a project's files), [RFC 0020](0020-a-projects-knowledge.md) (the store and its index), [RFC 0009](0009-connections-application-calls-and-provider-keys.md) (connections and their settings), [RFC 0066](0066-a-guarded-shell.md) (the `judge` connection, a connection with no actions) and agent-fs's RFC 0001 step 2 (a bucket as a place).

## In one paragraph

A project's files, the folders people and agents share, are kept today in one folder of a program connection, on the server's own disk. That suits one Mac. A server in Docker, on Kubernetes or on a cloud machine loses that disk when its container is replaced, and two servers would each see their own. This RFC lets the place be a bucket: a connection `bucket` with an endpoint, a bucket, a prefix and a key the broker keeps. The broker reads and writes it with agent-fs's `S3`, exactly as it does a folder with `Local`, so shares, versions, uploads, the index and the agents' file tools work unchanged.

## Words used here

- **Place:** where a project's files are kept, named by `PUT /v1/knowledge`'s `place`.
- **Bucket:** a bucket of S3, or of a store that speaks its API: R2, B2, MinIO, SeaweedFS and others.
- **Prefix:** the folder inside the bucket that is the place, such as `agentfellows/desk`.

## Why

- **A folder place is awkward off a Mac.** The broker reads the folder itself through agent-fs, so a folder connection can be named on Linux, but its program never starts there (programs need macOS's sandbox, RFC 0018), so adding it reports that its tools could not be listed, and the operator must know to mount a volume at that path.
- **A server's disk is the wrong home in the cloud.** Containers and pods are replaced, and a second server replica would see other files. A bucket outlives all of them and is reached the same way from each.
- **The work is mostly done.** The broker already reaches a project's files only through agent-fs's `Backend`, and agent-fs now has `S3`.

## How others do it

- **Object storage behind a file API** is how hosted agent platforms keep a workspace's files: the agent sees paths; the platform holds the bucket's key.
- **Applications on Kubernetes** keep uploads in S3-compatible storage, with the key in a secret, never in the pod running user code. Here that is the broker.

## The design

1. **A connection `bucket`.** A built-in connector with no actions, as `judge` has none, so no agent is ever given it. Its settings, each a person's (they say where a key is sent, RFC 0009):
   - `endpoint`, such as `https://s3.eu-central-1.amazonaws.com` or `https://<account>.r2.cloudflarestorage.com`; `https` only, as agent-fs refuses plain `http` but for this machine;
   - `bucket`;
   - `prefix`, empty for the whole bucket;
   - `region`, `auto` for R2.

   Its secrets are `access_key_id` and `secret_access_key`, kept by the broker like every key and never in an answer, an event or the audit log. A project may have several, each named, as any connection.
2. **Choosing it.** `PUT /v1/knowledge` takes a bucket connection's name as `place`, as it takes a folder program's today. It is checked when chosen: the broker lists the prefix once with the key, and a refusal, a wrong region or an unknown bucket is answered then, not at the first upload. Changing the place forgets the index, as today.
3. **The broker.** `knowledge_folder` becomes `knowledge_place`, which answers one of two places:

   ```rust
   enum Place {
       Folder(agent_fs::Local),
       Bucket(agent_fs::S3),
   }
   ```

   `Place` implements `Backend` by matching on the two. Every caller (the scan, reading, writing, versions, moves, uploads) is unchanged. For a bucket, the broker reads the two secrets as it reads any key, builds `S3` for the call and drops it after.
4. **What does not move.** Versions stay in `.versions/` inside the place, shares and roles in the server's tables, the index in Postgres. The agents' four file tools go through the server and the broker as before; no agent and no sandbox ever holds the bucket's key.
5. **Limits of a bucket.** agent-fs's: a folder moved at most 1,000 files at a time, and moving is a copy then a removal, so a move that fails half way leaves both halves, said in the error. The console says so beside Move.
6. **The console.** Connections gains Add a bucket: the four settings, the two secrets, and a check that lists the prefix. The Files settings list bucket connections beside folder connections as places.
7. **Running it.** The guide's Files page leads with a bucket for a server on Linux, Docker or Kubernetes, and keeps the folder for one Mac. The Helm chart's values gain nothing: the bucket is a project's connection, set by a person, not the operator's.

## What does not change

- Folder places on macOS, their programs and their checks.
- The file API, its scopes, shares, roles and versions.
- agent-fs's tools and rules.

## Steps

1. **The server and the broker:** the `bucket` connector, the place check, `Place`, every file path through it. Exit: the server's file tests, run against a stand-in S3 as well as a folder, pass unchanged; choosing a bucket with a wrong key is refused with the reason; no answer or audit entry holds a secret.
2. **The console and the guide.** Exit: a person adds a bucket and makes it the place from the console, and the guide's Files page shows it for Linux and Kubernetes.
3. **A live run.** A server in Docker on Linux, its files in a Cloudflare R2 bucket first, then a SeaweedFS one on the same machine: upload, share, an agent's read and write, a version restored. Recorded here.

## Exit criteria

A server with no macOS anywhere keeps a project's files in a bucket, with every file feature working as on a folder, and the bucket's key only ever in the broker.

## Open questions

1. **One bucket per project, or one for the server?** Recommended: per project, as a connection, so each project brings its own and a person decides. An operator-wide bucket with a prefix per project could come later, as a server setting.
2. **Move folder places into a bucket?** Recommended: no tool for it now. A project changing place starts with an empty index, as today; copying files across is the person's.

## Decided

Accepted 2026-12-19.

1. **One bucket per project,** as a connection its admin adds. A bucket for the whole server, set by the operator, is left for later.
2. **No tool moves a folder place's files into a bucket** for now, as recommended.
3. **The live run is on Cloudflare R2 first,** the store the first projects will use.

## Step 1: built

- **The connection.** `bucket` is a built-in connector in `connectors`, with no actions, its four settings each a person's (`sends_key`), and its keys `access_key_id` and `secret_access_key`. Its settings are checked when set: an address starting `https://` (or `http://` on this machine) with no path, a bucket's name, a prefix inside the bucket.
- **Choosing it.** `PUT /v1/knowledge` takes a bucket connection. The server asks the broker to list the bucket's top folder once (`/v1/knowledge/check`) before saving the choice, so a missing or wrong key is refused with what the store said.
- **The broker.** `knowledge_place` gives a `Place`, a folder or a bucket, each through agent-fs's `Backend`. A bucket's key is read from the secret store for each use and dropped with the place.
- **Tested** in `a_projects_files_are_kept_in_a_bucket`, against a stand-in S3 that answers only the right key: refused with no key and a wrong one, then saved twice with the earlier copy kept, moved with its history, an upload numbered, and every key inside the prefix.

## Step 2: built

- **The console.** The Files page offers *Keep files in a bucket* first, its address, bucket, folder, region and key given in one form: the settings saved, the keys given, then the bucket chosen, the server's refusal shown when it cannot reach it. A key already given is kept when its box is left empty. A folder connection is offered beside it, for macOS. At the top folder, *Where files are kept* says which bucket or folder it is, and *Keep them elsewhere* chooses another, saying nothing is copied.
- **The guide.** The Files page describes a bucket first, then a folder, then what moving does; the Kubernetes page sends a project there.

## Step 3: the live run

On 2026-12-19, `deploy/control-plane.yaml` ran the server, the broker and Postgres in Docker on Linux (arm64), the programs built on Debian. The test `files_in_a_live_bucket`, ignored unless asked for, drove it from another Linux container: a person signed in with a passkey, the bucket a Cloudflare R2 one, the agent's sandbox host the tests' stand-in for agent-workspace.

- **Chosen** as the console's form does: the settings, the keys, then the bucket. A wrong secret was refused when it was chosen, with R2's answer, `SignatureDoesNotMatch`; the right one was chosen.
- **A person's files:** a note saved twice with its earlier copy kept and put back, an upload under a taken name numbered, a note moved aside with its history.
- **An agent's:** given the plan alone, it read the plan and was refused the diary beside it, saved a note into its own folder, and searched both, the diary left out.
- **In the bucket,** read apart from the server, every file under the run's own folder.

Two things only R2 showed, before this run: an address given with the bucket on its end, as Cloudflare's dashboard shows it, which the connection's check refuses; and that R2 refuses a PUT without `Content-Length`, which agent-fs sent for an empty body (fixed in agent-fs). The exit criteria are met.
