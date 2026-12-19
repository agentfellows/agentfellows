# agent-fs

Files for AI agents: one set of MCP file tools over any place files are kept: a folder on this machine, or a bucket of S3 or a store that speaks its API, such as Cloudflare R2, Backblaze B2, MinIO or SeaweedFS ([RFC 0001](docs/rfcs/0001-files-for-agents.md)).

`fella-fs` is the program: one Rust binary, nothing to install beside it.

```sh
fella-fs ~/Documents/Brand            # read only
fella-fs --change ~/Documents/Drafts  # read and change
fella-fs --change s3://desk-files/team # a bucket, under the prefix team/
```

It speaks MCP over standard input and output, one JSON message a line.

## A bucket

`s3://bucket/prefix` names a bucket and the folder inside it that is the place. Its key comes from the environment:

| Variable | Is |
|---|---|
| `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY` | The key |
| `AWS_REGION` | The bucket's region, `us-east-1` when unset; `auto` for R2 |
| `FELLA_FS_S3_ENDPOINT` | The store's address, for a store other than AWS, such as `https://<account>.r2.cloudflarestorage.com`. Plain `http` only on this machine |

A bucket has no folders, only keys: a folder is every key that begins with its path and a `/`, and making an empty folder puts an empty key ending in `/`. Moving copies each key and then removes the old one, at most 1,000 files a folder. Requests go only to the store's address, never following a redirect, and the key only signs them: it is never sent or logged.

## Tools

| Tool | Does | Listed |
|---|---|---|
| `list_folder` | A folder's files and folders with sizes; with `recursive`, three levels down | always |
| `read_file` | A text file, at most 1 MiB; a file that is not text is described | always |
| `file_info` | File or folder, size, when it last changed | always |
| `search` | Files whose name or text holds the words, with the matching lines; at most 50 matches | always |
| `create_file` | A new text file; refused if one is there | `--change` |
| `replace_file` | A text file written whole (destructive) | `--change` |
| `edit_file` | One passage replaced; it must occur exactly once (destructive) | `--change` |
| `make_folder` | A folder, and any it is in | `--change` |
| `move` | A file or folder moved where nothing is (destructive) | `--change` |

No tool deletes. Each tool's MCP annotations say whether it reads, writes or may lose what was there, so a client can ask a person first.

## Paths

Every path is inside the place, such as `drafts/post.md`: never from `/` or `~`, never `.` or `..`. A link inside the folder that leads outside it reaches nothing. Another program that can change the folder could swap a file for such a link just as it is opened: the macOS sandbox the control plane runs `fella-fs` under stops that.

## Safety

`fella-fs` keeps itself to its folder. Run it under a sandbox as well, as the control plane does for every program ([its RFC 0018](../control-plane/docs/rfcs/0018-mcp-servers-that-are-programs.md)): the sandbox gives the folder to read or to change and closes everything else, so either wall alone is enough.

## Status

Both places are built: the folder (step 1) and a bucket (step 2). Not yet published as a crate.
