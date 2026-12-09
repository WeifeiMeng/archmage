import { ChevronRight, FolderOpen, LoaderCircle, Square } from "lucide-react";
import { useId, useMemo, useState } from "react";
import { api } from "./api";
import { CapabilityIcon } from "./CapabilityIcon";
import { attemptReplies, runFailureReason, runStateLabel, type AttemptReply, type ChatTurn, type WorkspaceKind } from "./chatModel";
import { capabilityDisplayName, isActive, type RunSnapshot } from "./model";
import { capabilityReplyId, RoutingProgress, routingStatus } from "./RoutingProgress";
import { useRunActivity } from "./useRunActivity";

type ChatTurnMessageProps = {
  turn: ChatTurn;
  workspaceKind: WorkspaceKind;
  onRefresh: () => void;
};

export function ChatTurnMessage({ turn, workspaceKind, onRefresh }: ChatTurnMessageProps) {
  const running = isActive(turn.state);
  const { activity, error, refresh } = useRunActivity(
    turn.runId,
    running,
    `${turn.state}:${turn.outcome}:${turn.readyForContinuation}`,
  );
  const [actionError, setActionError] = useState<string | null>(null);
  const [stopping, setStopping] = useState(false);
  const [showRunDetails, setShowRunDetails] = useState(false);
  const detailsId = useId();
  const replies = useMemo(
    () => activity ? attemptReplies(activity.snapshot, activity.events, activity.results) : [],
    [activity],
  );
  const reports = useMemo(() => new Map(activity?.events.flatMap((event) =>
    event.event_type === "archmage.progress" && event.attempt_id && typeof event.payload.message === "string"
      ? [[event.attempt_id, event.payload.message] as const] : [],
  )), [activity]);
  const final = activity?.events.find((event) => event.event_type === "archmage.final");
  const finalText = typeof final?.payload.message === "string" ? final.payload.message : null;
  const reason = activity && runFailureReason(activity.events, turn.state);
  const currentRoutingStatus = activity && routingStatus(activity.snapshot, activity.events);

  async function stopRun() {
    setActionError(null);
    setStopping(true);
    try {
      await api.cancelRun(turn.runId);
      onRefresh();
      await refresh();
    } catch (failure) {
      setActionError(String(failure));
    } finally {
      setStopping(false);
    }
  }

  return <article className="chat-turn" id={`turn-${turn.runId}`}>
    <div className="chat-task">
      <div className="chat-task-meta">
        <span>{turn.teamName}</span>
        <span><i className={`status-dot ${turn.state}`} />{runStateLabel(turn.state, turn.outcome)}</span>
      </div>
      <p>{turn.goal}</p>
    </div>
    {activity && replies.map((reply) => (
      <CapabilityReply key={reply.attemptId} reply={reply} snapshot={activity.snapshot} workspaceKind={workspaceKind} report={reports.get(reply.attemptId)} />
    ))}
    {running && (!replies.length || currentRoutingStatus) && <p className="chat-turn-status" role="status">
      <LoaderCircle className="spin" size={14} />
      {currentRoutingStatus ?? (turn.state === "running" ? "等待 Capability 回复" : "正在准备工作区")}
    </p>}
    {reason && <p className="chat-turn-status chat-turn-reason">{reason}</p>}
    {error && <p className="chat-turn-status" role="alert">{error}<button className="chat-action" onClick={() => void refresh()}>重试读取</button></p>}
    {actionError && <p className="chat-turn-status" role="alert">{actionError}</p>}
    {!running && !turn.readyForContinuation && !finalText && ["completed", "blocked", "failed"].includes(turn.state)
      && <p className="chat-turn-status" role="status"><LoaderCircle className="spin" size={14} />Archmage 正在整理最终答复</p>}
    {finalText && <section className="capability-reply capability-reply-final" aria-label="Archmage 最终答复">
      <div className="capability-avatar capability-avatar-archmage"><img className="archmage-reply-mark" src="/archmage-wizard-cutout.png" alt="" /></div>
      <div className="capability-reply-content">
        <header className="capability-reply-heading"><strong>Archmage</strong><span className="chat-reply-badge final">最终答复</span></header>
        <div className="chat-reply-text"><p>{finalText}</p></div>
      </div>
    </section>}
    <div className="chat-run-actions">
      <button className="chat-action chat-disclosure" aria-expanded={showRunDetails} aria-controls={detailsId}
        onClick={() => setShowRunDetails(!showRunDetails)}>
        <ChevronRight size={14} />运行详情
      </button>
      {activity?.snapshot.workspace && <button className="chat-action" onClick={() => {
        setActionError(null);
        void api.revealWorkspace(turn.runId).catch((failure) => setActionError(String(failure)));
      }}><FolderOpen size={14} />打开工作区</button>}
      {running && <button className="chat-action chat-stop" disabled={stopping} onClick={() => void stopRun()}>
        <Square size={12} />{stopping ? "正在停止" : "停止运行"}
      </button>}
    </div>
    <div id={detailsId} hidden={!showRunDetails} className="chat-inline-details chat-run-details">
      {showRunDetails && <>
        <dl>
          <dt>团队</dt><dd>{turn.teamName}</dd>
          <dt>状态</dt><dd>{runStateLabel(turn.state, turn.outcome)}</dd>
          {activity?.snapshot.workspace && <><dt>运行工作区</dt><dd><code>{activity.snapshot.workspace}</code></dd></>}
        </dl>
        {activity && <RoutingProgress snapshot={activity.snapshot} events={activity.events} results={activity.results} linkResults />}
        {!!activity?.snapshot.nodes.length && <section>
          <h4>能力进度</h4>
          <ul>{activity.snapshot.nodes.map((node) => <li key={node.id}>
            {capabilityDisplayName(activity.snapshot.capabilityConfigurations[node.key], node.key)} · {runStateLabel(node.state)}
          </li>)}</ul>
        </section>}
      </>}
    </div>
  </article>;
}

function CapabilityReply({ reply, snapshot, workspaceKind, report }: {
  reply: AttemptReply;
  snapshot: RunSnapshot;
  workspaceKind: WorkspaceKind;
  report?: string;
}) {
  const [expanded, setExpanded] = useState(false);
  const detailsId = useId();
  const node = snapshot.nodes.find((item) => item.id === reply.nodeId);
  const configuration = node && snapshot.capabilityConfigurations[node.key];
  const name = node ? capabilityDisplayName(configuration, node.key) : "Capability";
  const messages = reply.progress.filter((item) => item.kind === "message" && item.text);
  const activity = reply.progress.filter((item) => ["plan", "tool", "notice"].includes(item.kind));
  const result = reply.result;
  const summary = result?.output.summary_markdown ?? result?.output.summary;
  const text = typeof summary === "string" ? summary : null;
  const mainText = report ?? (text && !/^(?:[\[{]|```)/.test(text.trimStart()) ? text : null);
  const earlierMessages = messages.filter((message) => message.text?.trim() !== text?.trim());

  return <section className="capability-reply" id={capabilityReplyId(reply.attemptId)} aria-label={report ? `Archmage 汇报 · ${name}` : `${name} 的回复`}>
    <div className="capability-avatar"><CapabilityIcon capability={node?.key} icon={configuration?.icon} /></div>
    <div className="capability-reply-content">
      <header className="capability-reply-heading">
        <strong>{report ? "Archmage" : name}</strong>
        <span className={`chat-reply-badge ${reply.state}`}>{report ? `${name} · ` : ""}{runStateLabel(reply.state)}</span>
      </header>
      <div className="chat-reply-text">
        {mainText && <p>{mainText}</p>}
      </div>
      <button className="chat-action chat-disclosure" aria-expanded={expanded} aria-controls={detailsId}
        onClick={() => setExpanded(!expanded)}>
        <ChevronRight size={14} />{expanded ? "收起执行详情" : "查看执行详情"}
      </button>
      <div id={detailsId} hidden={!expanded} className="chat-inline-details">
        {expanded && <>
          {text && mainText !== text && <section><h4>能力原始摘要</h4><p>{text}</p></section>}
          {result ? <ResultDetails result={result} workspaceKind={workspaceKind} />
            : <p>{isActive(reply.state) || reply.state === "ready" ? "执行结果仍在生成。" : "这次执行没有可用的结果。"}</p>}
          {earlierMessages.length > 0 && <section>
            <h4>执行中的回复</h4>
            {earlierMessages.map((item) => <p key={item.sequence}>{item.text}</p>)}
          </section>}
          {activity.length > 0 && <section>
            <h4>计划和执行活动</h4>
            <ul>{activity.map((item) => <li key={item.sequence}>{item.label}{item.text && ` · ${item.text}`}</li>)}</ul>
          </section>}
        </>}
      </div>
    </div>
  </section>;
}

const outcomeLabels: Record<string, string> = {
  completed: "已完成", implemented: "已实现", passed: "通过", failed: "未通过", blocked: "已阻塞",
  approved: "已批准", changes_requested: "需要修改",
};

function ResultDetails({ result, workspaceKind }: { result: NonNullable<AttemptReply["result"]>; workspaceKind: WorkspaceKind }) {
  const output = result.output;
  const status = typeof output.status === "string" ? outcomeLabels[output.status] : undefined;
  const commands = recordList(output.commands);
  const issues = recordList(output.issues);
  const paths = stringList(output.changed_paths);
  return <>
    {status && <p><strong>结果</strong> · {status}</p>}
    {typeof output.details_markdown === "string" && output.details_markdown.trim() && <section><h4>交付详情</h4><p>{output.details_markdown}</p></section>}
    {typeof output.design_markdown === "string" && <section><h4>设计方案</h4><p>{output.design_markdown}</p></section>}
    {[
      ["验收条件", output.acceptance_criteria], ["实施步骤", output.implementation_steps],
      ["说明", output.notes], ["测试限制", output.limitations],
    ].map(([title, value]) => {
      const entries = stringList(value);
      return entries.length > 0 && <section key={String(title)}>
        <h4>{String(title)}</h4><ul>{entries.map((entry, index) => <li key={index}>{entry}</li>)}</ul>
      </section>;
    })}
    {commands.length > 0 && <section><h4>测试检查</h4><ul>{commands.map((command, index) => <li key={index}>
      <code>{String(command.command)}</code> · {outcomeLabels[String(command.status)] ?? String(command.status)}
      {typeof command.summary === "string" && <p>{command.summary}</p>}
    </li>)}</ul></section>}
    {issues.length > 0 && <section><h4>审阅意见</h4><ul>{issues.map((issue, index) => <li key={index}>
      <strong>{String(issue.severity)}</strong> · <code>{String(issue.path)}</code>
      {typeof issue.message === "string" && <p>{issue.message}</p>}
    </li>)}</ul></section>}
    {result.fileChanges ? <section className="chat-file-changes">
      <h4>文件改动 · {result.fileChanges.length} 项</h4>
      {result.fileChanges.length === 0 ? <p>没有文件改动</p> : <ul>{result.fileChanges.map((item) => <li key={item.path} data-change={item.change}>
        <span>{({ added: "新增", modified: "修改", deleted: "删除" })[item.change]}</span><code>{item.path}</code>
      </li>)}</ul>}
    </section> : paths.length > 0 && <section><h4>报告的改动文件</h4>
      <ul>{paths.map((path, index) => <li key={index}><code>{path}</code></li>)}</ul>
    </section>}
    {result.changesetArtifactId && !result.fileChanges && <details className="chat-activity">
      <summary>{workspaceKind === "git_worktree" ? "Git 改动记录" : "改动记录"}</summary>
      <p><code>{result.changesetArtifactId}</code></p>
    </details>}
  </>;
}

function stringList(value: unknown): string[] {
  return Array.isArray(value) ? value.filter((item): item is string => typeof item === "string") : [];
}

function recordList(value: unknown): Record<string, unknown>[] {
  return Array.isArray(value) ? value.filter((item): item is Record<string, unknown> => !!item && typeof item === "object") : [];
}
