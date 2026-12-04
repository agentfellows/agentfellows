# agent-fs

Files for AI agents: one set of MCP file tools over any place files are kept. A folder on this machine is the first place; S3 and the stores that speak it are next ([RFC 0001](docs/rfcs/0001-files-for-agents.md)).

`fella-fs` is the program: one Rust binary, nothing to install beside it.

```sh
fella-fs ~/Documents/Brand            # read only
fella-fs --change ~/Documents/Drafts  # read and change
```

It speaks MCP over standard input and output, one JSON message a line.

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

Step 1, the folder, is built. Not yet published as a crate.
