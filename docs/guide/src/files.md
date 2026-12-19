# Files

People and agents can share folders. Each folder says who can read, add to or change it, and text files keep their earlier versions.

The examples use two clients of the [SDK](sdk.md): `fella`, with your application's key, and `person`, with a signed-in person's session.

## Choose where files are kept

A project keeps its files in a bucket, or in one folder on the server's machine. A bucket suits any machine, and is the one to use in Docker or on [Kubernetes](kubernetes.md): it outlives the server's containers, and every server reaches the same files. A folder suits one Mac.

### In a bucket

Any store that speaks S3's API will do: Cloudflare R2, AWS S3, Backblaze B2, MinIO or SeaweedFS. A person sets the connection `bucket`, gives its key, then chooses it:

```ts
await orThrow(
  person.PUT("/v1/connections/{name}/settings", {
    params: { path: { name: "bucket" } },
    body: {
      endpoint: "https://<account-id>.r2.cloudflarestorage.com",
      bucket: "desk-files",
      prefix: "agentfellows/desk",
      region: "auto",
    },
  }),
);
for (const [secret, value] of [
  ["access_key_id", keyId],
  ["secret_access_key", secretKey],
]) {
  await orThrow(
    person.PUT("/v1/connections/{name}/secrets/{secret}", {
      params: { path: { name: "bucket", secret } },
      body: { value },
    }),
  );
}
await orThrow(person.PUT("/v1/knowledge", { body: { place: "bucket" } }));
```

```python
person.set_connection_settings(
    "bucket",
    body={
        "endpoint": "https://<account-id>.r2.cloudflarestorage.com",
        "bucket": "desk-files",
        "prefix": "agentfellows/desk",
        "region": "auto",
    },
)
person.put_connection_secret("bucket", "access_key_id", value=key_id)
person.put_connection_secret("bucket", "secret_access_key", value=secret_key)
person.set_knowledge_place(place="bucket")
```

| Setting | What it is |
|---|---|
| `endpoint` | The store's address alone: `https://<account-id>.r2.cloudflarestorage.com` for R2, `https://s3.<region>.amazonaws.com` for AWS |
| `bucket` | The bucket's name |
| `prefix` | Optional: the folder inside the bucket the files are kept under. Nothing else in the bucket is reached |
| `region` | `auto` for R2, the default; the bucket's region for AWS |

The server tries the bucket once before choosing it, so a wrong key, name or prefix is refused at once. The key stays with the [credential broker](credentials.md): no agent and no page is ever given it. Give it read and write on this bucket alone; R2 calls that an API token with Object Read & Write.

The console's Files page has the same form, under *Keep files in a bucket*.

### In a folder

On macOS, a person adds the folder as a connection, then chooses it:

```ts
await orThrow(
  person.POST("/v1/mcp-programs", {
    body: {
      name: "project_files",
      title: "Project files",
      command: ["npx", "-y", "@modelcontextprotocol/server-filesystem@2.4.1", folder],
      change: [folder],
      network: true,
    },
  }),
);
await orThrow(person.PUT("/v1/knowledge", { body: { place: "project_files" } }));
```

```python
person.add_mcp_program(
    name="project_files",
    title="Project files",
    command=["npx", "-y", "@modelcontextprotocol/server-filesystem@2.4.1", folder],
    change=[folder],
    network=True,
)
person.set_knowledge_place(place="project_files")
```

`network` lets `npx` download the package.

### Moving them

Choosing another place starts it as it is: nothing is copied, and the files in the old place stay there. The index is built again from the new place.

## Save and read

```ts
await orThrow(
  fella.PUT("/v1/files/text", {
    body: { path: "Shared/plan.md", text: "# Plan\n\nShip version 2.4 on Thursday.\n" },
  }),
);
const file = await orThrow(
  fella.GET("/v1/files/text", { params: { query: { path: "Shared/plan.md" } } }),
);
const { versions } = await orThrow(
  fella.GET("/v1/files/versions", { params: { query: { path: "Shared/plan.md" } } }),
);
```

```python
fella.save_file_text(
    path="Shared/plan.md", text="# Plan\n\nShip version 2.4 on Thursday.\n"
)
file = fella.get_file_text(path="Shared/plan.md")
versions = fella.list_file_versions(path="Shared/plan.md")["versions"]
```

`POST /v1/files/restore` puts an earlier version back. `POST /v1/files/upload` adds a file of any type, up to 20 MB.

## Share a folder

```ts
await orThrow(
  person.PUT("/v1/files/shares", {
    body: { folder: "Shared", member: { kind: "agent", id: agentId }, role: "change" },
  }),
);
```

```python
person.share_files(
    folder="Shared", member={"kind": "agent", "id": agent_id}, role="change"
)
```

| Role | Can |
|---|---|
| `read` | Read |
| `add` | Read, and add files |
| `change` | Read, add and change files |
| `manage` | Everything, including sharing |

A share covers the folders inside. A restricted folder takes only its own shares.

## Give a run a file

Upload it with `POST /v1/agents/{id}/uploads`, then name the answer's `id` in the run's `inputs`.

Reference: [Files API](api/files.md).
