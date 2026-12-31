#!/usr/bin/env python3
"""Writes fella/src/models.json, the models `fella init` offers for each
provider, from the public list at models.dev (MIT License).

    python3 scripts/update-models.py

Run it before a release. `fella` carries the list, so a setup asks no third
party for it, and a person can type a model that is newer than the list.
"""

import json
import pathlib
import urllib.request

LIST = "https://models.dev/api.json"
OUT = pathlib.Path(__file__).parent.parent / "fella/src/models.json"

# Each provider's id there, and the model to offer first.
FIRST = {
    "anthropic": "claude-sonnet-5-5",
    "deepseek": "deepseek-flash",
    "moonshotai": "kimi-k3.1-pro",
    "minimax": "MiniMax-M4",
    "openrouter": "anthropic/claude-sonnet-5.5",
}
# OpenRouter has hundreds: the newest of the best-known makers'.
MAKERS = ("anthropic", "openai", "google", "deepseek", "moonshotai", "z-ai", "qwen", "mistralai", "x-ai", "minimax")
EACH_MAKER = 5
# A profile offers at most 100 (MOST_MODELS in the control plane).
MOST = 60


def usable(model):
    """An agent's model calls tools and writes text."""
    return (
        model.get("tool_call")
        and "text" in model["modalities"]["output"]
        and model.get("status") != "deprecated"
        and "cost" in model
        and not any(c in model["id"] for c in " ,\"'\\~:")
    )


def prices(cost):
    """Dollars for a million tokens. Where long prompts cost more, the higher
    price: a budget may stop an agent early, and never late."""
    levels = [cost, *cost.get("tiers", [])]
    top = lambda name, other=0: max(level.get(name, level.get(other, 0)) for level in levels)
    return {
        "input": top("input"),
        "output": top("output"),
        "cache_read": top("cache_read", "input"),
        "cache_write": top("cache_write", "input"),
    }


def main():
    request = urllib.request.Request(LIST, headers={"user-agent": "update-models"})
    with urllib.request.urlopen(request, timeout=60) as answer:
        providers = json.load(answer)
    out = {}
    for provider, first in FIRST.items():
        models = [m for m in providers[provider]["models"].values() if usable(m)]
        models.sort(key=lambda m: (m["release_date"], m["id"]), reverse=True)
        if provider == "openrouter":
            models = [
                m
                for maker in MAKERS
                for m in [m for m in models if m["id"].startswith(maker + "/")][:EACH_MAKER]
            ]
        # `False` sorts before `True`: the first one first, the rest as they are.
        models.sort(key=lambda m: m["id"] != first)
        if not models or models[0]["id"] != first:
            raise SystemExit(f"{provider} no longer has {first}: choose another in this script")
        out[provider] = [{"id": m["id"], **prices(m["cost"])} for m in models[:MOST]]
    rows = ",\n".join(
        f"  {json.dumps(p)}: [\n" + ",\n".join(f"    {json.dumps(m)}" for m in models) + "\n  ]"
        for p, models in out.items()
    )
    OUT.write_text("{\n" + rows + "\n}\n")
    print({p: len(m) for p, m in out.items()})


main()
