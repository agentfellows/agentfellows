#!/usr/bin/env python3
"""Prints the licenses of all the outside code in a package's programs, for
the THIRD-PARTY-LICENSES file that scripts/package.sh puts beside them.

Usage: scripts/third-party-licenses.py TARGET AGENT_WORKSPACE > FILE

It asks cargo which crates the Rust programs are built from, and go which
modules are in agent-workspace's aw, then collects each one's own license
files. A license that several share word for word is printed once, under all
their names. It stops with an error when it finds no license for something,
so a release never leaves one out. Python 3 and nothing else.
"""
import html
import json
import os
import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
# What package.sh builds: keep the two in step.
RUST = ["-p", "fella", "-p", "agentfellows-server", "-p", "agent-fs"]
FEATURES = ["--features", "agentfellows-server/vendored-openssl"]
# A file with a license or a notice in it, by its name.
NAMES = re.compile(r"^(.*-)?(licen[cs]e|copying|notice|unlicense|copyright)([-_.].*)?$", re.I)
# Source files are never the license, whatever they are called.
CODE = {".rs", ".go", ".c", ".h", ".py", ".pl", ".s", ".json", ".toml"}


def run(*command, cwd=ROOT, env=None):
    return subprocess.run(command, cwd=cwd, env=env, check=True, stdout=subprocess.PIPE, text=True).stdout


def license_files(folder):
    """Every license file in a folder and the folders below it."""
    found = [f for f in sorted(pathlib.Path(folder).rglob("*")) if f.is_file() and NAMES.match(f.name) and f.suffix.lower() not in CODE]
    return [f.read_text(errors="replace") for f in found]


def usual_text(expression, authors):
    """The text of a license whose package names it but does not include it."""
    if "MIT" in expression:
        # NOTICE ends with the MIT License; its first line is the copyright.
        terms = (ROOT / "NOTICE").read_text().split("Permission is hereby granted", 1)[1]
        return f"MIT License\n\nCopyright (c) {', '.join(authors) or 'its authors'}\n\nPermission is hereby granted" + re.sub(r"^  ", "", terms, flags=re.M)
    if "Apache-2.0" in expression:
        return (ROOT / "LICENSE").read_text()
    if "MPL-2.0" in expression:
        return (ROOT / "scripts/licenses/MPL-2.0.txt").read_text()
    return None


def crates(target):
    """Each crate in the Rust programs: its name, license, address and texts."""
    known = {(p["name"], p["version"]): p for p in json.loads(run("cargo", "metadata", "--format-version", "1", "--locked", *FEATURES))["packages"]}
    # Build dependencies too: OpenSSL's source comes in one.
    tree = run("cargo", "tree", *RUST, *FEATURES, "--target", target, "-e", "normal,build", "--prefix", "none", "--format", "{p}", "--locked")
    for name, version in sorted({(w[0], w[1][1:]) for w in map(str.split, tree.splitlines()) if len(w) > 1}):
        crate = known[(name, version)]
        if crate["source"] is None and "vendor" not in crate["manifest_path"]:
            continue  # One of our own.
        expression = crate["license"] or ""
        # An author's email address stays out of the file.
        authors = [re.sub(r"\s*<[^>]*>", "", a) for a in crate["authors"]]
        texts = license_files(pathlib.Path(crate["manifest_path"]).parent) or [usual_text(expression, authors)]
        yield f"{name} {version}", expression, crate["repository"], texts


def modules(target, workspace):
    """Each Go module in aw."""
    env = os.environ | {"CGO_ENABLED": "0", "GOOS": "darwin" if "darwin" in target else "linux", "GOARCH": "arm64" if target.startswith("aarch64") else "amd64"}
    run("go", "mod", "download", cwd=workspace, env=env)
    listed = run("go", "list", "-deps", "-f", "{{with .Module}}{{.Path}}\t{{.Version}}\t{{.Dir}}{{end}}", "./cmd/aw", cwd=workspace, env=env)
    for path, version, folder in sorted({tuple(line.split("\t")) for line in listed.splitlines() if line}):
        # agent-workspace itself has no version here: its own files at the top.
        texts = license_files(folder) if version else [(pathlib.Path(folder) / f).read_text() for f in ("LICENSE", "NOTICE")]
        yield f"{path} {version}".strip(), "", f"https://{path}", texts


def languages(workspace):
    """The standard libraries, which are inside every program."""
    page = pathlib.Path(run("rustc", "--print", "sysroot").strip()) / "share/doc/rust/COPYRIGHT-library.html"
    body = re.sub(r"<(style|script|head)\b.*?</\1>", "", page.read_text(), flags=re.S)
    text = html.unescape(re.sub(r"<[^>]+>", "", body))
    yield "Rust standard library", "MIT OR Apache-2.0", "https://github.com/rust-lang/rust", [re.sub(r"\n\s*\n\s*\n+", "\n\n", text)]
    home = pathlib.Path(run("go", "env", "GOROOT", cwd=workspace).strip())
    # Homebrew keeps Go's license one folder up.
    files = [f for f in (home / "LICENSE", home.parent / "LICENSE") if f.exists()]
    yield "Go standard library", "BSD-3-Clause", "https://go.dev", [f.read_text() for f in files[:1]]


def main():
    target, workspace = sys.argv[1], pathlib.Path(sys.argv[2]).resolve()
    everything = [*crates(target), *modules(target, workspace), *languages(workspace)]
    missing = [name for name, _, _, texts in everything if not any(texts)]
    if missing:
        sys.exit(f"no license found for: {', '.join(missing)}")

    print("Licenses of the software in this package that others wrote.\n")
    print("First, everything the programs are built from; then each license, with\nthe names of what it covers. NOTICE says more about the main ones.\n")
    for name, expression, address, _ in everything:
        print(f"- {name}{f' ({expression})' if expression else ''} {address or ''}".rstrip())
    # The same words, however they are wrapped, are one license.
    shared = {}
    for name, _, _, texts in everything:
        for text in texts:
            names, _ = shared.setdefault(" ".join(text.split()), ([], text))
            if name not in names:
                names.append(name)
    for names, text in shared.values():
        print(f"\n{'=' * 72}\n{', '.join(names)}\n{'=' * 72}\n\n{text.strip()}")
    print(f"{len(everything)} packages, {len(shared)} licenses", file=sys.stderr)


main()
