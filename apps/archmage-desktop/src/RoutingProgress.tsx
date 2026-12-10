import type { AttemptResult } from "./chatModel";
import { capabilityDisplayName, isActive, type RunEvent, type RunSnapshot } from "./model";

export function capabilityReplyId(attemptId: string): string {
  return `capability-reply-${attemptId}`;
}

export function routingStatus(snapshot: RunSnapshot, events: RunEvent[]): string | null {
  if (snapshot.team?.graph.mode !== "routed" || !isActive(snapshot.state)) return null;
  const latest = events.filter((event) => event.event_type === "routing.started" || event.event_type === "routing.decided").at(-1);
  if (latest?.event_type === "routing.started") {
    const sequence = latest.payload.sequence;
    return typeof sequence === "number" && sequence > 1
      ? "Archmage 正在判断是否已解答" : "Archmage 正在判断下一步";
  }
  const active = snapshot.flowDeliveries?.find((delivery) => delivery.state === "running" || delivery.state === "queued");
  if (!active) {
    const decision = latest?.payload.decision as { action?: string } | undefined;
    return decision?.action && decision.action !== "dispatch" ? "Archmage 正在整理答复" : null;
  }
  const name = capabilityDisplayName(snapshot.capabilityConfigurations[active.target], active.target);
  return active.state === "running" ? `${name} 正在执行` : `${name} 准备执行`;
}

export function RoutingProgress({ snapshot, events, results, attemptId, linkResults = false, compact = false }: {
  snapshot: RunSnapshot;
  events: RunEvent[];
  results: AttemptResult[];
  attemptId?: string;
  linkResults?: boolean;
  compact?: boolean;
}) {
  const memberName = (result: AttemptResult) => {
    const node = snapshot.nodes.find((item) => item.id === result.nodeId);
    return node ? capabilityDisplayName(snapshot.capabilityConfigurations[node.key], node.key) : "Capability";
  };
  const decisions = events.filter((event) => event.event_type === "routing.decided").flatMap((event) => {
    const decision = event.payload.decision as Record<string, unknown> | null | undefined;
    if (!decision || !["dispatch", "complete", "answer", "clarify", "blocked"].includes(String(decision.action))) return [];
    const delivery = snapshot.flowDeliveries?.find((item) => item.sequence === event.payload.sequence);
    const capabilityId = typeof decision.capability_id === "string" ? decision.capability_id : delivery?.target;
    const member = snapshot.nodes.find((node) => node.key === capabilityId);
    const name = member ? capabilityDisplayName(snapshot.capabilityConfigurations[member.key], member.key) : capabilityId;
    const selectedArtifactIds = Array.isArray(decision.artifact_ids) ? decision.artifact_ids : [];
    const triggerAttemptId = event.payload.triggerAttemptId;
    const related = results.filter((result) => selectedArtifactIds.includes(result.resultArtifactId)
      || result.attemptId === delivery?.attemptId || result.attemptId === triggerAttemptId);
    if (attemptId && attemptId !== triggerAttemptId && attemptId !== delivery?.attemptId
      && !related.some((result) => result.attemptId === attemptId)) return [];
    const label = decision.action === "dispatch" ? `交给 ${name ?? "Capability"}`
      : decision.action === "complete" ? "选择完成"
        : decision.action === "answer" ? "直接答复"
          : decision.action === "clarify" ? "向用户提问" : "报告阻塞";
    const source = results.find((result) => result.attemptId === triggerAttemptId)
      ?? related.find((result) => selectedArtifactIds.includes(result.resultArtifactId));
    const firstStep = event.payload.sequence === 1;
    const from = source ? memberName(source) : firstStep ? "你" : undefined;
    const to = decision.action === "dispatch" ? name ?? "Capability" : "你";
    const path = [...(from === undefined ? [] : [from]), "Archmage", to].join(" → ");
    return [{
      eventSequence: event.sequence,
      action: decision.action,
      label,
      path,
      reason: typeof decision.reason === "string" ? decision.reason : "",
      related: related.filter((result) => result.attemptId !== attemptId),
    }];
  });
  if (compact) {
    const final = events.find((event) => event.event_type === "archmage.final");
    const deliveryEvents = events.filter((event) => event.event_type === "node.succeeded" || event.event_type === "node.blocked");
    const delivered = results.map((result) => ({
      result,
      order: deliveryEvents.find((event) => event.attempt_id === result.attemptId)?.sequence ?? Infinity,
    })).sort((left, right) => left.order - right.order).map(({ result }) => result);
    return <section className="chat-routing chat-delivery-flow" aria-label="交付与流转">
      {decisions.length > 0 ? <ol>{decisions.map((decision) => <li key={decision.eventSequence}>
        <div className="chat-delivery-step"><strong>{decision.path}</strong>{decision.action !== "dispatch" && <span>{decision.label}</span>}</div>
        {decision.reason && <p>{decision.reason}</p>}
        {decision.related.length > 0 && <div className="chat-delivery-links">{decision.related.map((result) =>
          <a key={result.attemptId} href={`#${capabilityReplyId(result.attemptId)}`}>{memberName(result)} 的交付</a>,
        )}</div>}
      </li>)}</ol> : delivered.length > 0 ? <ol>{delivered.map((result) => <li key={result.attemptId}>
        <div className="chat-delivery-step">
          <strong>{memberName(result)} → Archmage</strong>
          <a href={`#${capabilityReplyId(result.attemptId)}`}>查看交付</a>
        </div>
      </li>)}</ol> : !final && <p>暂无交付或流转记录</p>}
      {final && !decisions.some((decision) => decision.action !== "dispatch")
        && <div className="chat-delivery-step"><strong>Archmage → 你</strong>
          <span>{final.payload.kind === "clarification" ? "向用户提问" : final.payload.kind === "blocked" ? "报告阻塞" : "最终答复"}</span>
        </div>}
    </section>;
  }
  if (!decisions.length) return null;

  return <section className="chat-routing" aria-label="动态路由">
    <h4>动态路由</h4>
    <ol>{decisions.map(({ eventSequence, label, reason, related }) => <li key={eventSequence}>
      <strong>{label}</strong>
      {reason && <p>{reason}</p>}
      {related.length > 0 && <ul aria-label="关联交付">{related.map((result) => {
        const node = snapshot.nodes.find((item) => item.id === result.nodeId);
        const name = node ? capabilityDisplayName(snapshot.capabilityConfigurations[node.key], node.key) : "Capability";
        const summary = result.output.summary_markdown ?? result.output.summary;
        const text = typeof summary === "string" ? `${name} · ${summary.split(/\r?\n/, 1)[0].slice(0, 120)}` : `${name} 的交付`;
        return <li key={result.attemptId}>{linkResults ? <a href={`#${capabilityReplyId(result.attemptId)}`}>{text}</a> : text}</li>;
      })}</ul>}
    </li>)}</ol>
  </section>;
}
