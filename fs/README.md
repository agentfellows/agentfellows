# agent-fs

Files for AI agents: one set of MCP file tools over any place files are kept. That can be a folder on this machine, or a bucket of S3 or a store that speaks its API, such as Cloudflare R2, Backblaze B2, MinIO or SeaweedFS ([RFC 0001](docs/rfcs/0001-files-for-agents.md)). If you want an agent to read, search or edit files, and you want to choose exactly where it can reach, agent-fs gives it the tools.

`fella-fs` is the program: one Rust binary, with nothing else to install.

```sh
fella-fs ~/Documents/Brand            # read only
fella-fs --change ~/Documents/Drafts  # read and change
fella-fs --change s3://desk-files/team # a bucket, under the prefix team/
```

It speaks MCP over standard input and output, one JSON message a line.

## A bucket

`s3://bucket/prefix` names a bucket and the folder inside it that is the place. The key comes from the environment:

| Variable | Is |
|---|---|
| `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY` | The key |
| `AWS_REGION` | The bucket's region, `us-east-1` when unset, and `auto` for R2 |
| `FELLA_FS_S3_ENDPOINT` | The store's address, for a store other than AWS, such as `https://<account>.r2.cloudflarestorage.com`. Plain `http` only on this machine |

A bucket has keys and no real folders. A folder is every key that begins with its path and a `/`, and making an empty folder puts an empty key ending in `/`. Moving copies each key and then removes the old one, for at most 1,000 files a folder. Requests go only to the store's address and don't follow redirects, and the key is used to sign them, so it is never sent or logged.

## Tools

| Tool | Does | Listed |
|---|---|---|
| `list_folder` | A folder's files and folders with sizes; with `recursive`, three levels down | always |
| `read_file` | A text file, at most 1 MiB; a file that isn't text is described | always |
| `file_info` | File or folder, size, when it last changed | always |
| `search` | Files whose name or text holds the words, with the matching lines; at most 50 matches | always |
| `create_file` | A new text file; turned away if one is already there | `--change` |
| `replace_file` | A text file written whole (destructive) | `--change` |
| `edit_file` | One passage replaced; the passage has to occur exactly once (destructive) | `--change` |
| `make_folder` | A folder, and any it is in | `--change` |
| `move` | A file or folder moved where nothing is (destructive) | `--change` |

None of the tools deletes. A program that uses the library can, with `Backend::remove`, which no tool calls. Each tool's MCP annotations say whether it reads, writes or may lose what was there, so a client can ask a person first.

## Paths

Every path is inside the place, such as `drafts/post.md`, and doesn't start from `/` or `~` or use `.` or `..`. A link inside the folder that leads outside it reaches nothing. Another program that can change the folder could swap a file for such a link just as it is opened, and the macOS sandbox the control plane runs `fella-fs` under prevents that.

## Safety

`fella-fs` keeps itself to its folder. It works well under a sandbox too, as the control plane runs every program ([its RFC 0018](../control-plane/docs/rfcs/0018-mcp-servers-that-are-programs.md)): the sandbox gives the folder to read or to change and closes everything else, so either wall alone is enough.

## Status

Both places are built: the folder (step 1) and a bucket (step 2). It isn't published as a crate yet.
