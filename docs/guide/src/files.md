# Files

People and agents can share folders. Each folder says who can read, add to or change it, and text files keep their earlier versions.

The examples use two clients of the [SDK](sdk.md): `fella`, with your application's key, and `person`, with a signed-in person's session.

## Choose where files are kept

A project keeps its files in one folder on the server's machine. On macOS, a person adds the folder as a connection, then chooses it:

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
