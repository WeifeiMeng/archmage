import type { AttemptResult } from "./chatModel";
import { capabilityDisplayName, isActive, type RunEvent, type RunSnapshot } from "./model";

export function capabilityReplyId(attemptId: string): string {
  return `capability-reply-${attemptId}`;
}

export function routingStatus(snapshot: RunSnapshot, events: RunEvent[]): string | null {
  if (snapshot.team?.graph.mode !== "routed" || !isActive(snapshot.state)) return null;
  const latest = events.filter((event) => event.event_type === "routing.started" || event.event_type === "routing.decided").at(-1);
  if (latest?.event_type === "routing.started") return "正在选择 Capability";
  const active = snapshot.flowDeliveries?.find((delivery) => delivery.state === "running" || delivery.state === "queued");
  if (!active) return null;
  const name = capabilityDisplayName(snapshot.capabilityConfigurations[active.target], active.target);
  return active.state === "running" ? `${name} 正在执行` : `${name} 准备执行`;
}

export function RoutingProgress({ snapshot, events, results, linkResults = false }: {
  snapshot: RunSnapshot;
  events: RunEvent[];
  results: AttemptResult[];
  linkResults?: boolean;
}) {
  const decisions = events.filter((event) => event.event_type === "routing.decided").flatMap((event) => {
    const decision = event.payload.decision as Record<string, unknown> | null | undefined;
    if (!decision || !["dispatch", "complete", "blocked"].includes(String(decision.action))) return [];
    const delivery = snapshot.flowDeliveries?.find((item) => item.sequence === event.payload.sequence);
    const capabilityId = typeof decision.capability_id === "string" ? decision.capability_id : delivery?.target;
    const member = snapshot.nodes.find((node) => node.key === capabilityId);
    const name = member ? capabilityDisplayName(snapshot.capabilityConfigurations[member.key], member.key) : capabilityId;
    const selectedArtifactIds = Array.isArray(decision.artifact_ids) ? decision.artifact_ids : [];
    const related = results.filter((result) => selectedArtifactIds.includes(result.resultArtifactId) || result.attemptId === delivery?.attemptId);
    const label = decision.action === "dispatch" ? `交给 ${name ?? "Capability"}`
      : decision.action === "complete" ? "选择完成" : "报告阻塞";
    return [{
      eventSequence: event.sequence,
      label,
      reason: typeof decision.reason === "string" ? decision.reason : "",
      related,
    }];
  });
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
