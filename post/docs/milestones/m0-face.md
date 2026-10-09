# M0: Face

- **Status:** 🟡 In progress
- **Goal:** Someone who has never heard of agent-post can find it, understand what problem it solves, and see how it will be built.

## Scope

In: the repository, a README that states the problem, the architecture overview, the first decision records, RFC 0001, the milestone plan, a landing page.

Out: any working code.

## Exit criteria

- [x] README states the problem before the features, and says plainly that nothing is built yet
- [x] Architecture overview with vocabulary, components, guarantees and trust model
- [x] ADRs 0001 to 0006 and RFC 0001
- [ ] The nearby projects listed in the README have each been tried hands-on, and the README says how agent-post differs based on that
- [x] A landing page that states the problem and the design, and claims only what exists (`site/index.html`, one static file with no external fonts or scripts; where it is hosted is decided with the release)
- [x] The license is confirmed: Apache 2.0 (2026-10-07)
- [ ] The repository is made public

## Work items

| Item | Doc | Status |
|---|---|---|
| Repository scaffold, Go module, license | — | ✅ |
| README and architecture overview | [architecture](../architecture.md) | ✅ |
| Decision records | [ADRs](../decisions/) | ✅ |
| Message model | [RFC 0001](../rfcs/0001-message-model-and-guarantees.md) | ✅ Draft |
| Hands-on comparison with nearby projects | — | ⚪ |
| Landing page | `site/index.html` | ✅ |
