import { ChevronRight } from "lucide-react";
import { useId, useState, type ReactNode } from "react";
import { CapabilityIcon } from "./CapabilityIcon";
import { outcomeLabels, ResultDetails } from "./ChatResultDetails";
import { runStateLabel, type AttemptReply, type AttemptResult, type WorkspaceKind } from "./chatModel";
import { capabilityDisplayName, isActive, type RunEvent, type RunSnapshot } from "./model";
import { capabilityReplyId, RoutingProgress } from "./RoutingProgress";

type ExecutionProps = {
  reply: AttemptReply;
  snapshot: RunSnapshot;
  events: RunEvent[];
  results: AttemptResult[];
  workspaceKind: WorkspaceKind;
};

export function capabilityForAttempt(snapshot: RunSnapshot, reply: AttemptReply) {
  const key = snapshot.nodes.find((node) => node.id === reply.nodeId)?.key;
  const configuration = key && snapshot.capabilityConfigurations[key];
  return { key, icon: configuration?.icon, name: key ? capabilityDisplayName(configuration, key) : "Capability" };
}

export function capabilitySummary(result?: AttemptResult): string | undefined {
  return [result?.output.summary_markdown, result?.output.summary].find((value): value is string => {
    if (typeof value !== "string" || !value.trim() || /^```json\b/i.test(value.trimStart())) return false;
    if (!/^[\[{]/.test(value.trimStart())) return true;
    try {
      JSON.parse(value);
      return false;
    } catch {
      return true;
    }
  });
}

export function ArchmageReply({ id, label, badge, message, children }: {
  id?: string;
  label: string;
  badge: string;
  message: string;
  children?: ReactNode;
}) {
  return <section id={id} className="capability-reply capability-reply-final" aria-label={label}>
    <div className="capability-avatar capability-avatar-archmage"><img className="archmage-reply-mark" src="/archmage-wizard-cutout.png" alt="" /></div>
    <div className="capability-reply-content">
      <header className="capability-reply-heading"><strong>Archmage</strong><span className="chat-reply-badge final">{badge}</span></header>
      <div className="chat-reply-text"><p>{message}</p></div>
      {children}
    </div>
  </section>;
}

export function CapabilityReply(props: ExecutionProps) {
  const { reply, snapshot } = props;
  const { key, icon, name } = capabilityForAttempt(snapshot, reply);
  const text = capabilitySummary(reply.result);
  const id = capabilityReplyId(reply.attemptId);
  if (!text && reply.report?.message.trim()) return (
    <ArchmageReply id={id} label={`Archmage 汇报 · ${name}`} badge={`${name} · 执行汇报`} message={reply.report.message}>
      <ExecutionDetails {...props} displayedReport />
    </ArchmageReply>
  );
  const status = reply.result?.output.status;
  const label = typeof status === "string" ? outcomeLabels[status] : undefined;
  return <section id={id} className="capability-reply" aria-label={`${name} 的回复`}>
    <div className="capability-avatar"><CapabilityIcon capability={key} icon={icon} /></div>
    <div className="capability-reply-content">
      <header className="capability-reply-heading">
        <strong>{name}</strong><span className={`chat-reply-badge ${label ? status : reply.state}`}>{label ?? runStateLabel(reply.state)}</span>
      </header>
      <div className="chat-reply-text"><p>{text ?? "已提交结构化交付。"}</p></div>
      <ExecutionDetails {...props} />
    </div>
  </section>;
}

type DetailProps = ExecutionProps & { displayedReport?: boolean };

export function ExecutionDetails(props: DetailProps) {
  const [expanded, setExpanded] = useState(false);
  const detailsId = useId();
  return <>
    <button className="chat-action chat-disclosure" aria-expanded={expanded} aria-controls={detailsId}
      onClick={() => setExpanded(!expanded)}>
      <ChevronRight size={14} />{expanded ? "收起执行详情" : "查看执行详情"}
    </button>
    <div id={detailsId} hidden={!expanded} className="chat-inline-details">
      {expanded && <ExecutionDetailContent {...props} />}
    </div>
  </>;
}

export function ExecutionDetailContent({ reply, snapshot, events, results, workspaceKind, displayedReport }: DetailProps) {
  const messages = reply.progress.filter((item) => item.kind === "message" && item.text);
  const activity = reply.progress.filter((item) => item.kind !== "message");
  return <>
    {!displayedReport && reply.report && <section><h4>Archmage 执行汇报</h4><p>{reply.report.message}</p></section>}
    {reply.failure && <section><h4>执行原因</h4><p>{reply.failure}</p></section>}
    {reply.result ? <ResultDetails result={reply.result} workspaceKind={workspaceKind} />
      : <p>{isActive(reply.state) || reply.state === "ready" ? "执行结果仍在生成。" : "这次执行没有可用的结果。"}</p>}
    {messages.length > 0 && <section>
      <h4>Agent 实时输出</h4>
      {messages.map((item) => <p key={item.sequence}>{item.text}</p>)}
    </section>}
    {activity.length > 0 && <section>
      <h4>计划和执行活动</h4>
      <ul>{activity.map((item) => <li key={item.sequence}>{item.label}{item.status && ` · ${item.status}`}{item.text && ` · ${item.text}`}</li>)}</ul>
    </section>}
    <RoutingProgress snapshot={snapshot} events={events} results={results} attemptId={reply.attemptId} linkResults />
  </>;
}
