# ADR 0004: A Google Cloud Secret Manager store, signed in without key files

- **Status:** Accepted
- **Date:** 2026-10-14

## Context

ADR 0003 shipped the file store first and named Google Cloud Secret Manager as the next store. A file keeps every secret in plaintext on the machine; a managed store keeps them encrypted at rest, versioned, and logs every access. Reading a managed store needs a credential of its own, so the question is which credential, and what it leaves on disk.

## Decision

We will add `GoogleStore`, behind a `google` cargo feature so the file store's users take on no HTTP client.

- **A read is the latest version** of the secret with the same name, in one project. Secret Manager's secret IDs accept exactly the names `valid_name` accepts, so a name works in either store. A trailing newline is dropped, as `echo ... | gcloud secrets create` adds one.
- **Values are never cached.** Every read asks Secret Manager, so a new version takes effect on the next read and every read is in Google's access log, as every file-store read reads the file.
- **Two ways to sign in, neither a key file.** On a workstation, the person's own Google sign-in saved by `gcloud auth application-default login`: a refresh token Google can revoke, refused if other users can read the file, as with the file store. On Google Cloud, the machine's own service account from its metadata server, with nothing on disk. Service account key files are refused, with a message saying what to use instead: they are long-lived, easy to copy, and Google advises against them.
- **Credentials are found as Google's own tools find them:** `GOOGLE_APPLICATION_CREDENTIALS`, then gcloud's saved sign-in, then the metadata server.
- **Access tokens are cached in memory** until a minute before they expire, behind a lock, so concurrent reads sign in once.
- **No value or token in an error.** Errors carry the HTTP status and Google's message, which names a resource or permission. Bodies holding a token or a value are held as `Secret` from the moment they arrive.
- **Base64 is decoded in the crate,** in twenty tested lines, so a value passes through as few hands as possible.
- `names()` lists the project's secrets, for an application to check at start that the store can be reached.

## Consequences

- An application moves from the file store to Secret Manager by changing one constructor; grants and tool code are unchanged.
- On a workstation, the secrets leave the disk, and what remains is one revocable sign-in, limited by the IAM roles given to that person. Losing the machine means revoking that sign-in, not rotating every secret.
- The account needs `roles/secretmanager.secretAccessor`, and `roles/secretmanager.viewer` for `names()`.
- Every read is a network call. A program that reads often pays Secret Manager's per-access price and its latency; caching values was rejected for now, for the access log and rotation.
- Workload identity federation for other clouds, and other managed stores, are later stores behind the same trait.
