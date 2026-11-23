# RFC 0044: A child's wake is its parent's kind of work

**Status:** Proposed and built, 2026-11-23. Changes one rule of [RFC 0041](0041-child-runs.md) (child runs). Builds on [RFC 0006](0006-wake-hours-caps-and-schedules.md) (woken work's switch, hours and caps) and [RFC 0035](0035-every-run-admitted.md) (runs asked for directly).

## Summary

When a child run ends, RFC 0041 wakes its parent's agent with the child's answer, and the project's settings for woken work held that wake: with woken work switched off it was refused, so a lead agent a person was talking to started a child and never heard back. The child itself was never held by those settings, as it was asked for directly. Now the wake is the same kind of work as the parent it carries on: when the parent was asked for directly, the switch, the hours and the caps do not hold the wake and its run is not counted as woken work; when the parent was itself woken work, they hold it as before.

## Design

- **Which kind:** a parent run carrying the label `woken` is woken work; any other parent was asked for directly by a person or an application. A child's wake records which, and the server alone sets it: no caller of `POST /v1/wakes` can.
- **A wake that carries on direct work:** its shift is not held by the switch, the hours or the caps for woken work. The kill switch, an update on its way and the agent's own pre-flight (its budget, its places, a paused agent) still hold it.
- **Its run:** it does not carry the label `woken`, so the caps for woken work do not count it, and it carries on the direct work in the next level down: a child that run starts wakes it as direct work again.
- **A shift with several wakes:** it is woken work unless every one of its wakes carries on direct work.
- **No migration.**

## Why

A lead agent that hands parts of an owner's request to children is one piece of work the owner asked for. Its children start without the settings for woken work, as runs asked for directly; the run that reads their answers is part of the same work and must run whether or not the owner lets agents work on their own.
