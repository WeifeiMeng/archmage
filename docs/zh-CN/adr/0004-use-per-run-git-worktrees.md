简体中文 | [English](../../en/adr/0004-use-per-run-git-worktrees.md)

# ADR 0004：独立运行与对话的工作区

**状态：** 已接受

**日期：** 2026-09-16

## 背景

Capability Agent 需要共享的代码事实，而并发 Workflow Run 不能相互覆盖，也不能覆盖用户正在使用的 checkout。

## 决策

独立 CLI Run 从源仓库已提交的 `HEAD` 创建 Git worktree。同一 Run 的节点在读写 lease 约束下共享该 worktree。CLI 和桌面对话都默认使用 detached HEAD，用户显式指定新分支名时才创建该分支。

桌面对话以所选文件夹开始。选择已有提交的 Git 仓库根目录时，首轮创建隔离 worktree。选择其他文件夹时，首轮直接使用所选目录。后续消息各自创建 Run，并接续该对话的实际工作区与上一轮结果。同一目录或重叠目录由 Runtime 串行调度，直到上一个 Run 完成执行和进程清理。

## 后果

- 不同目录的 Run 可以并行。使用同一工作区续发时保留已存在的文件改动。
- 创建隔离 Git worktree 从已提交基线开始。直接使用普通文件夹时，改动写入用户所选目录。
- S0 保留 worktree 与 branch 供检查，绝不自动 merge 或 push。
- 清理与 branch 集成保留为后续显式功能。
