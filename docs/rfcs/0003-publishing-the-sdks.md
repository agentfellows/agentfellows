# RFC 0003: Publishing the SDKs

- **Status:** Accepted, 2026-12-19: each open question as recommended
- **Date:** 2026-12-19

## Summary

The SDKs are attached to each release as package files, as RFC 0001 decided while the repository was private: `agentfellows-sdk-X.Y.Z.tgz` for TypeScript, and a wheel and a source archive for Python. This RFC puts them on the registries when the repository goes public: `@agentfellows/sdk` on npm and `agentfellows` on PyPI, so an application installs them with `npm install @agentfellows/sdk` and `pip install agentfellows`.

## Where they stand

| | TypeScript | Python |
|---|---|---|
| Name | `@agentfellows/sdk`, free on npm on 2026-12-19 | `agentfellows`, free on PyPI on 2026-12-19 |
| Version | 0.4.0, fella's version | 0.4.0, fella's version |
| Package built by | `pnpm pack` in `release.yml` | `uv build` in `release.yml` |
| Runs when installed | No, see below | Yes: the v0.4.0 wheel installs and imports in a clean environment |
| `private` | `"private": true` in `package.json` | none |

The TypeScript package holds its `.ts` source, and `exports` names `./src/index.ts`. Node strips types from a `.ts` file only outside `node_modules`, so the package installed from the release file fails in plain Node with `ERR_UNSUPPORTED_NODE_MODULES_TYPE_STRIPPING`. It works today only from a clone, `pnpm add ../sdk`, where the files stay outside `node_modules`, and through a bundler. The package must be built before it is published.

## Design

### The TypeScript package is built

- `pnpm build` runs `tsc -p tsconfig.build.json`, which writes JavaScript and declarations to `dist/` with `rewriteRelativeImportExtensions`, so `./client.ts` becomes `./client.js`.
- `exports` names `./dist/index.js` and `./dist/passkeys.js` with their `types`, and `files` lists `dist`, `README.md` and `LICENSE`.
- `prepack` runs the build, so `pnpm pack` and `npm publish` always carry it.
- The repository's own uses, the examples and the tests, keep importing the source.
- `"private": true` goes, and `publishConfig.access` is `public`, which a scoped package needs.
- CI packs the package, installs the file in an empty folder and imports it with plain Node, so the failure above cannot come back.

### Published by the release

A new workflow, `publish.yml`, runs when a person publishes a draft release. It takes the SDK files already attached to that release, so what is published is what was read in the draft, and publishes them:

- **npm:** `npm publish agentfellows-sdk-X.Y.Z.tgz` with trusted publishing. GitHub's OIDC token is exchanged for a short-lived one; no npm token is stored. npm adds provenance, which links the package to the commit and workflow that built it.
- **PyPI:** `pypa/gh-action-pypi-publish` with trusted publishing, also with no stored token.

Each job has `id-token: write` and a GitHub environment, `npm` and `pypi`, that only tags may use.

npm's trusted publishing works on GitHub's own runners only, and PyPI's publishing action supports other runners only on a best-effort basis. Both jobs run on `ubuntu-latest`. The usage limit that moved CI to Ubicloud does not apply here: GitHub's standard runners are free for a public repository. The packages are still built on Ubicloud by `release.yml`, as today.

### Versions

The SDKs keep fella's version, as now. A version on a registry cannot be replaced. A broken release is fixed by the next patch version, and the broken one is deprecated on npm and yanked on PyPI.

## Steps

1. **Build the TypeScript package.** Exit: the packed file installs in an empty folder and `import { createClient } from "@agentfellows/sdk"` runs in Node 24; CI checks it.
2. **Make the accounts, by the maintainer.** On npm, the organization `agentfellows`, with two-factor authentication required. On PyPI, an account with two-factor authentication and a pending trusted publisher for the project `agentfellows`, the repository `agentfellows/agentfellows`, the workflow `publish.yml` and the environment `pypi`. Exit: both exist.
3. **`publish.yml`.** Exit: merged; it does nothing until a release is published.
4. **The first publish, after the repository is public.** npm sets up a trusted publisher only on a package that exists, so the first version goes up by hand from the maintainer's machine: `npm publish --access public agentfellows-sdk-X.Y.Z.tgz`, from the release. Then the trusted publisher is added on npm for `publish.yml` and the environment `npm`, and publishing with a token is turned off in the package's settings. PyPI's first upload is made by `publish.yml` through the pending publisher. Exit: both packages install from their registry.
5. **The words.** The READMEs, the guide's quickstart and SDK page, and the site say `npm install @agentfellows/sdk` and `pip install agentfellows`, and the changelog names the first version on the registries. Exit: no page tells a reader to install from a release file.

Steps 1 to 3 can be done while the repository is private. Steps 4 and 5 wait for it to be public.

## Open questions

1. **The first version on the registries.** Recommended: the first release made after the repository is public, whatever its number, so the registries and the public repository start together.
2. **The release files.** Keep attaching the SDK files to each release after the registries have them? Recommended: yes. They cost nothing, and `publish.yml` publishes from them.
