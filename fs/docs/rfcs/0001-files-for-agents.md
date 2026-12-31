# RFC 0001: Files for agents

- **Status:** Accepted, 2026-11-06; step 1 built; step 2 (a bucket) built, 2026-12-19
- **Created:** 2026-11-06
- **Component:** `fs/src/` (crate `agent-fs`, program `fella-fs`)
- **Related:** the control plane's RFC 0018 (MCP servers that are programs), RFC 0013 (connectors as data)

## Summary

Agents often need files: a folder of brand assets to read, a folder of drafts to write into, later a bucket of exports. Today that means running someone else's files MCP server, usually through Node, beside a broker that holds every key. `fella-fs` is an MCP server of this repository, one Rust program with no runtime to install: the same file tools over any place files are kept. The first place is a folder on the machine; S3 and the stores that speak S3 are next.

## Two layers

1. **The tools agents see,** the same wherever the files are: list a folder, read a file, file info, search, and for a connection that may change files, create, replace and edit a file, make a folder and move. Each tool says what it can do in MCP's annotations: reading tools are `readOnlyHint`; creating a file or a folder is a write; replacing, editing and moving a file can lose what was there, so they are `destructiveHint`, and an application that asks a person before such calls can.
2. **Where the files are,** a backend behind one trait, `Backend`: list, read, info, write, make a folder, rename. The tools are written once over it. A backend for a folder on the machine, `Local`, is the first. Search is done by the tools over list and read, so a backend need not know how.

## Paths

A tool takes a path inside its place, such as `drafts/post.md`, never an absolute one. `Rel` refuses an empty path part, `.` and `..`, a NUL and a path from `/`, so no tool can name anything outside its place. `Local` also resolves each path it touches, links included, and refuses one that ends outside its folder, so a link inside the folder pointing elsewhere reaches nothing.

## Limits

A file read is at most 1 MiB, and only text is read: a file that is not UTF-8 is described, not returned. A folder lists at most 1,000 entries. Search reads at most 2,000 files and answers at most 50 matches. A write is at most 1 MiB. Each limit is said in the tool's answer when reached, so the agent knows the list is not all.

## Running

`fella-fs [--change] <folder>` serves MCP over standard input and output, one JSON message a line. Without `--change`, the writing tools are not listed and are refused if called. It is meant to run as a program of the control plane (RFC 0018), under its sandbox, which closes everything but the folder and the network: the program's own checks and the sandbox are two walls, either enough on its own.

## S3, next

A backend for S3 and the stores that speak it (R2, B2, MinIO): a bucket and a prefix as the place, list and get and put as the backend's calls. Its key is the broker's, given to the program in its environment as any program's are (RFC 0018). The sandbox cannot keep a program to one host, so the program keeps itself to its endpoint. It is its own step, with its own exit.

## Not in this

- Deleting a file: no tool deletes. A file can be moved, which a person may be asked about. A program that uses the library can remove a file or a folder with `Backend::remove`, which no tool calls.
- Binary files: read as a description, never as bytes. Images for models are later.
- A command-line interface over files in the style of a shell, as the AgentVFS specification proposes: to be read and weighed once this exists.

## Exit criteria

1. **The local folder.** `agent-fs` with `Rel`, `Backend`, `Local`, the tools and the MCP server; `fella-fs` the program. Exit: tests that a path outside the folder is refused, by `..` and by a link; that without `--change` no writing tool is listed or done; that each tool answers as described with its limits; and, on macOS, that `fella-fs` runs as a program under the control plane's sandbox and reads its folder.
2. **S3.** Exit: the same tools over a bucket, tested against a stand-in S3.

## Step 2: built

Built 2026-12-19, as `S3` beside `Local`, with no change to the tools.

- **The place** is a bucket and a prefix, reached by path (`https://store/bucket/key`), so one address serves AWS and the stores that speak its API. A key outside the prefix is never named: paths are `Rel`, and a listing leaves out any key that is not one name under the folder listed.
- **Requests** are signed with AWS Signature Version 4, with the `hmac` and `sha2` crates. The signer is tested against signatures botocore made, among them the one AWS's documentation gives for its example. Requests never follow a redirect, and plain `http` is refused but for this machine.
- **Folders** are prefixes. An empty folder is an empty key ending in `/`. A new file needs its folder to exist, as in a folder on disk. A file made without leave to replace is sent with `If-None-Match: *` as well as checked first, so two writers cannot both create it.
- **Moving** copies each key, then removes the old one, at most 1,000 files a folder. An empty folder's own key is made anew, not copied, as some stores refuse to copy it.
- **`fella-fs s3://bucket/prefix`** reads its key from `AWS_ACCESS_KEY_ID` and `AWS_SECRET_ACCESS_KEY`, with `AWS_REGION` and `FELLA_FS_S3_ENDPOINT`.
- **Tested** against a stand-in S3 in the tests, and once by hand against SeaweedFS 2026 in Docker, which checks every signature: every tool, the refusals included. That run found two things the stand-in had not: SeaweedFS refuses to copy a folder's empty key, and keeps listing a folder after its last key moves away. Both are handled, and the stand-in now refuses that copy too. A second run by hand, against Cloudflare R2 on 2026-12-19, found a third: R2 refuses a PUT with no `Content-Length`, which an empty body (a folder's marker, a copy) was sent without. Every PUT now states its length, the stand-in refuses one that does not, and the same tools then all worked on R2.
- **Not yet:** the control plane keeping a project's files in a bucket. A project's files are kept through a folder program, which runs only on macOS today; a bucket as that place, its key with the broker, is the control plane's to design.
