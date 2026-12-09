[简体中文](../../zh-CN/adr/0004-use-per-run-git-worktrees.md) | English

# ADR 0004: Workspaces for Standalone Runs and Chats

**Status:** Accepted

**Date:** 2026-09-16

## Context

Capability Agents need a shared coding reality, while concurrent Workflow Runs must not overwrite one another or the user's active checkout.

## Decision

A standalone CLI Run creates a Git worktree from the source repository's committed `HEAD`. Its nodes share that worktree under read/write leases. CLI and desktop Git worktrees use detached HEAD by default and create a branch only when the user explicitly names one.

A desktop chat starts from the selected folder. Selecting a Git repository root with an existing commit creates an isolated worktree on the first turn. Other folders are used directly. Each follow-up creates a separate Run and inherits the chat's execution directory and the previous turn's results. The runtime serializes Runs with identical or overlapping directories through execution and process cleanup.

## Consequences

- Runs with separate directories can execute concurrently. Following up in the same workspace preserves its current file changes.
- An isolated Git worktree starts from a committed baseline. A Run using an ordinary folder writes changes to the selected directory.
- S0 retains worktrees and branches for inspection and never merges or pushes automatically.
- Cleanup and branch integration remain explicit later features.
