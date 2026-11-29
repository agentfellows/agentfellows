# RFC 0055: Trusting a plugin from a repository

**Status:** Accepted and built, 2026-11-29. Builds on [RFC 0053](0053-a-projects-plugins.md) (a project's plugins) and [RFC 0054](0054-skills-from-a-repository.md) (skills from a repository).

## Summary

A plugin installed from a repository could never be trusted, because nobody checked the repository's next commit. Its skills stayed outside content for good, so every run that read one sent nothing without a person, however carefully the person had read it. This RFC lets a plugin from a repository be trusted at the one commit installed, named in full: a person can check that commit, and the trust covers nothing else. An update to a newer commit is untrusted again until a person trusts it there.

## Why

A research desk's owner adds a release-notes skill from someone's repository, reads every file of it, and wants the desk to use it like the desk's own. The application can mark it trusted for its own purposes, but the server still treats the skill as outside content, so each run that reads it is held back from sending. The person's check is lost. Trust tied to a commit keeps the reason for RFC 0053's rule, that an unchecked change is never trusted, and gives back the check a person did.

## Design

1. **A plan request may set `trusted` for a git source whose `ref` is a commit in full,** 40 hexadecimal digits, as it may for an archive with its fingerprint. A tag, a branch, a short commit or no ref is refused as before, since each can name a different commit tomorrow.
2. **An update of an installed plugin naming its own repository, folder and folders, at the commit it is installed at, changes only its trust,** as an archive's does: no checkout, no Tuff plan, the note "only its trust changes", and applied by the same fingerprint check, so a plan made before the plugin changed is not applied after. The same trust it has already is unchanged.
3. **An update to a newer commit is planned as before, untrusted unless asked with that commit in full.** The application asks for an update without trust, so a trusted plugin that moves is outside content again until a person trusts the new commit.

## What this does not do

It does not check the repository for anyone: what a person read and decided is theirs. An application may run its own checks before it offers the person the choice.
