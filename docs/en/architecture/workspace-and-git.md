[简体中文](../../zh-CN/architecture/workspace-and-git.md) | English

# Workspace and Git

## Desktop chat workspaces

A project binds one source folder. Chats in that project inherit the folder, while temporary chats can select their own. Separate chats in the same Git project each get an isolated worktree.

Before the first turn, the composer shows the selected folder and where the Run will execute. A Git repository root with an existing commit gets an isolated worktree. Ordinary folders, repository subdirectories, and repositories without a commit are used directly. For a direct folder, the runtime compares file snapshots to record additions, modifications, and deletions by relative path.

Each follow-up starts a separate Run in the chat's execution directory and receives the previous Run's validated results and artifact references. The runtime checks directory identity and validates the branch and `HEAD` for Git worktrees. A Run holds exclusive access to the directory and overlapping paths through execution and cleanup. If files change outside the previous Run, the composer requests confirmation before continuing with the current contents.

## Git worktree baseline

When creating a Git worktree, Archmage resolves the source repository's canonical path and current `HEAD`. That commit becomes the immutable baseline for the workspace.

Uncommitted changes in the source worktree are not copied into the run workspace. Their presence is recorded as a warning so users understand that the run starts from `HEAD`, not from their dirty working tree.

## Worktree lifecycle

A standalone Git Run or the first turn of a Git chat receives:

```text
checkout:  detached HEAD by default, or the explicitly requested new branch
worktree:  <archmage-data>/worktrees/<run-id>
baseline:  <source-repository HEAD at creation>
```

Creation is idempotent against the persisted workspace record. Branch or directory collisions fail closed unless the existing resources can be proven to belong to the same Run.

S0 leaves the branch and worktree intact after success, failure, or cancellation and prints their locations. It never automatically commits, merges, pushes, removes the worktree, or deletes the branch.

## Access modes and lease

Every node declares `none`, `read`, or `write` access. The scheduler grants an exclusive workspace lease to a writer. Readers use frozen Context Snapshots and cannot overlap a live writer on the same worktree.

S0 mappings are:

| Capability Agent | Access | Codex sandbox |
|---|---|---|
| Designer | `read` | `read-only` |
| Coder | `write` | `workspace-write` |
| Tester | `write` | `workspace-write` |
| Reviewer | `read` | `read-only` |

Tester is a writer because builds and tests commonly create local files even when source code should remain unchanged. A post-test diff invariant records and classifies any source changes made during validation.

## Safety invariants

- Provider processes run with the worktree as their working root.
- S0 never uses `danger-full-access`.
- The source repository's checked-out branch is not changed.
- Capability instructions forbid Git commits, and the run worktree's `HEAD` must remain equal to the persisted baseline throughout S0.
- Diff artifacts are computed against the persisted baseline.
- The runtime records branch, worktree path, baseline, and current commit before every write-capable node.
- Credentials are inherited through the provider's supported authentication mechanism and are never copied into prompts, events, or artifacts.
