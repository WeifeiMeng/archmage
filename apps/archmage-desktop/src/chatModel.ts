import { progressFromEvent, type AgentProgress } from "./agentProgress";
import { isActive, type NodeSnapshot, type RunEvent, type RunSnapshot } from "./model";

export type WorkspaceKind = "folder" | "git_worktree";

export type ChatFolder = {
  folder: string;
  workspaceKind: WorkspaceKind;
};

export type Project = ChatFolder & {
  id: string;
  name: string;
};

export type ChatSummary = ChatFolder & {
  id: string;
  title: string;
  projectId?: string | null;
  workspace: string | null;
  branch: string | null;
  turns: ChatTurn[];
};

export type ChatTurn = {
  requestId: string;
  runId: string;
  parentRunId: string | null;
  goal: string;
  teamId: string;
  teamName: string;
  state: string;
  outcome: string | null;
  createdAt: string;
  readyForContinuation: boolean;
};

export type ChatTurnRequest = {
  requestId: string;
  chatId?: string;
  projectId?: string;
  folder?: string;
  goal: string;
  teamId: string;
  targetBranch?: string;
  parentRunId?: string;
  confirmation?: string;
};

export function folderDisplayName(folder: string): string {
  return folder.split(/[\\/]/).filter(Boolean).at(-1) ?? folder;
}

export type ChatTurnResponse =
  | { status: "accepted"; chatId: string; runId: string }
  | { status: "confirmation_required"; confirmation: string; reason: string };

export type AttemptResult = NonNullable<NodeSnapshot["result"]> & {
  nodeId: string;
  fileChanges?: { path: string; change: "added" | "modified" | "deleted" }[];
};

export type RunTarget = { runId: string };

export type AttemptReply = {
  nodeId: string;
  attemptId: string;
  state: string;
  progress: AgentProgress[];
  commitSequence?: number;
  report?: { sequence: number; message: string };
  failure?: string;
  result?: AttemptResult;
};

const attemptStates: Record<string, string> = {
  "attempt.created": "ready",
  "node.started": "running",
  "node.succeeded": "succeeded",
  "node.blocked": "blocked",
  "node.failed": "failed",
  "node.cancelled": "cancelled",
  "node.interrupted": "interrupted",
};

export function attemptReplies(snapshot: RunSnapshot, events: RunEvent[], results: AttemptResult[]): AttemptReply[] {
  const replies = new Map<string, AttemptReply>();
  const nodes = new Map(snapshot.nodes.map((node) => [node.id, node]));
  for (const event of events) {
    if (!event.node_id || !event.attempt_id || !nodes.has(event.node_id)) continue;
    const state = attemptStates[event.event_type];
    const progress = progressFromEvent(event);
    const report = event.event_type === "archmage.progress" && typeof event.payload.message === "string"
      ? { sequence: event.sequence, message: event.payload.message } : undefined;
    if (!state && !progress && !report) continue;
    const reply = replies.get(event.attempt_id) ?? {
      nodeId: event.node_id,
      attemptId: event.attempt_id,
      state: "running",
      progress: [],
    };
    if (state) {
      reply.state = state;
      const reason = event.payload.reason ?? event.payload.error ?? event.payload.error_code;
      if (state === "succeeded" || typeof event.payload.result_artifact_id === "string") {
        reply.commitSequence = event.sequence;
      } else if (typeof reason === "string" && reason.trim()) {
        reply.failure = reason;
      }
    }
    if (progress) reply.progress.push(progress);
    if (report) reply.report = report;
    replies.set(reply.attemptId, reply);
  }
  const eventsCaughtUp = !(snapshot.lastEventSequence > (events.at(-1)?.sequence ?? 0));
  for (const result of results) {
    const reply = replies.get(result.attemptId);
    // The result and snapshot are read after events and can already include a newer commit.
    if (!eventsCaughtUp && reply?.commitSequence === undefined) continue;
    if (reply) {
      reply.result = result;
      if (reply.state === "running" || reply.state === "ready") reply.state = "succeeded";
    } else {
      replies.set(result.attemptId, {
        nodeId: result.nodeId,
        attemptId: result.attemptId,
        state: "succeeded",
        progress: [],
        result,
      });
    }
  }
  // Run-wide cancellation and interruption can end an attempt without a node event.
  if (!isActive(snapshot.state)) {
    for (const reply of replies.values()) {
      if (reply.state === "running" || reply.state === "ready") {
        const nodeState = nodes.get(reply.nodeId)?.state;
        reply.state = nodeState === "running" || nodeState === "ready"
          ? snapshot.state
          : nodeState ?? snapshot.state;
      }
    }
  }
  return [...replies.values()].sort((left, right) =>
    (left.commitSequence ?? left.report?.sequence ?? Number.MAX_SAFE_INTEGER)
      - (right.commitSequence ?? right.report?.sequence ?? Number.MAX_SAFE_INTEGER),
  );
}

export function runStateLabel(state: string, outcome?: string | null): string {
  if (outcome === "clarification_blocked") return "等待补充";
  if (state === "completed") return outcome === "changes_requested" ? "需要修改" : "已完成";
  return ({
    pending: "等待",
    ready: "准备执行",
    running: "运行中",
    succeeded: "已完成",
    blocked: "已阻塞",
    failed: "失败",
    interrupted: "已中断",
    cancelled: "已取消",
    created: "已创建",
    provisioning: "准备中",
  } as Record<string, string>)[state] ?? state;
}

export function runFailure(events: RunEvent[], state: string): { reason: string; time: string } | undefined {
  const newestFirst = [...events].reverse();
  const recovery = newestFirst.find((event) => event.event_type === "workspace.recovery_failed");
  if (typeof recovery?.payload.reason === "string") return { reason: recovery.payload.reason, time: recovery.created_at };
  if (state !== "failed" && state !== "blocked" && state !== "interrupted") return;
  for (const event of newestFirst) {
    if (event.event_type === "agent.progress") continue;
    const reason = event.payload.reason ?? event.payload.error ?? event.payload.error_code;
    if (typeof reason === "string" && reason.trim()) return { reason, time: event.created_at };
  }
}
