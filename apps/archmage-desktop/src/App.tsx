import { useEffect, useRef, useState } from "react";
import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { confirm } from "@tauri-apps/plugin-dialog";
import { Check, ChevronRight, Circle, LoaderCircle } from "lucide-react";
import { api } from "./api";
import { AgentManagement } from "./AgentManagement";
import { CapabilityIcon } from "./CapabilityIcon";
import { CapabilityManagement } from "./CapabilityManagement";
import { TeamManagement } from "./TeamManagement";
import { RoutingProgress } from "./RoutingProgress";
import { ArchmageLlmSettings } from "./ArchmageLlmSettings";
import { SettingsView } from "./SettingsView";
import { SettingsShell } from "./SettingsShell";
import { RunHeaderActions } from "./RunHeaderActions";
import { FlowDeliverySwimlane } from "./FlowDeliverySwimlane";
import { AgentLiveOutput } from "./AgentLiveOutput";
import { RunSplitPane } from "./RunSplitPane";
import { ChatHome } from "./ChatHome";
import { attemptReplies, runStateLabel, type AttemptResult, type RunTarget } from "./chatModel";
import { useRunActivity } from "./useRunActivity";
import { progressForNode } from "./agentProgress";
import { flowLaneMembers } from "./flowDelivery";
import { consultationEdgeState, shouldConfirmTeamExit } from "./teamGraph";
import { applyTheme, DEFAULT_THEME, persistTheme, type Theme } from "./theme";
import "./agents.css";
import "./capabilities.css";
import "./blocked.css";
import {
  capabilityDisplayName,
  isActive,
  providerLabel,
  shouldConfirmCapabilityExit,
  type AppView,
  type RunEvent,
  type RunSnapshot,
  type TimelineState,
} from "./model";

type AppProps = { initialTheme?: Theme };

export default function App({ initialTheme = DEFAULT_THEME }: AppProps) {
  const [view, setView] = useState<AppView>("runs");
  const [detail, setDetail] = useState<RunTarget | null>(null);
  const [capabilityDirty, setCapabilityDirty] = useState(false);
  const [teamDirty, setTeamDirty] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [theme, setTheme] = useState<Theme>(initialTheme);
  const dirtyRef = useRef(false);

  useEffect(() => { dirtyRef.current = capabilityDirty || teamDirty; }, [capabilityDirty, teamDirty]);

  function changeTheme(nextTheme: Theme) {
    setTheme(nextTheme);
    applyTheme(nextTheme);
    persistTheme(nextTheme);
  }

  async function navigate(nextView: AppView) {
    if (shouldConfirmCapabilityExit(view, nextView, capabilityDirty)) {
      const discard = await confirm("能力有未保存的修改，确定离开并放弃吗？", { title: "离开 能力管理", kind: "warning" });
      if (!discard) return;
    }
    if (shouldConfirmTeamExit(view, nextView, teamDirty)) {
      const discard = await confirm("团队有未保存的修改，确定离开并放弃吗？", { title: "离开团队管理", kind: "warning" });
      if (!discard) return;
    }
    if (nextView !== "capabilities") setCapabilityDirty(false);
    if (nextView !== "teams") setTeamDirty(false);
    setError(null);
    setView(nextView);
  }

  useEffect(() => {
    if (!isTauri()) return;
    let stop: (() => void) | undefined;
    let stopped = false;
    const window = getCurrentWindow();
    void window.onCloseRequested(async (event) => {
      event.preventDefault();
      if (dirtyRef.current) {
        const discard = await confirm("配置有未保存的修改，确定放弃并关闭吗？", { title: "关闭 Archmage", kind: "warning" });
        if (!discard) return;
      }
      try {
        const active = await api.activeRunIds();
        if (active.length > 0) {
          const shouldClose = await confirm(
            `仍有 ${active.length} 个 Run 在执行。关闭会取消这些 Run，确定继续吗？`,
            { title: "关闭 Archmage", kind: "warning", okLabel: "取消 Run 并关闭", cancelLabel: "继续运行" },
          );
          if (!shouldClose) return;
          await Promise.all(active.map((runId) => api.cancelRun(runId)));
        }
        await window.destroy();
      } catch (reason) {
        setError(String(reason));
      }
    }).then((unlisten) => {
      if (stopped) unlisten();
      else stop = unlisten;
    }).catch((reason) => { if (!stopped) setError(String(reason)); });
    return () => {
      stopped = true;
      stop?.();
    };
  }, []);

  return <>
    {error && <div className="error-banner" role="alert">{error}<button onClick={() => setError(null)}>关闭</button></div>}
    <ChatHome
      active={view === "runs"}
      detail={detail && view === "runs" ? <RunDetails key={`${detail.runId}:${detail.nodeId}:${detail.attemptId}`} target={detail} onError={setError} /> : undefined}
      detailRunId={detail?.runId}
      onSettings={() => void navigate("settings")}
      onManageTeams={() => void navigate("teams")}
      onManageCapabilities={() => void navigate("capabilities")}
      onOpenRun={setDetail}
      onReturnToChat={() => setDetail(null)}
    />
    {view !== "runs" && <div className="settings-app-shell">
      <SettingsShell activeView={view} onNavigate={(nextView) => void navigate(nextView)} onBack={() => void navigate("runs")}>
        {view === "agents" ? <AgentManagement onError={setError} onOpenCapabilities={() => void navigate("capabilities")} />
          : view === "capabilities" ? <CapabilityManagement onError={setError} onDirtyChange={setCapabilityDirty} />
          : view === "teams" ? <TeamManagement onError={setError} onDirtyChange={setTeamDirty} />
          : view === "archmage-llm" ? <ArchmageLlmSettings />
          : <SettingsView theme={theme} onThemeChange={changeTheme} />}
      </SettingsShell>
    </div>}
  </>;
}

function RunDetails({ target, onError }: { target: RunTarget; onError: (error: string) => void }) {
  const { activity, error, refresh } = useRunActivity(target.runId, true);
  if (!activity) {
    return error
      ? <div className="loading" role="alert">{error}<button className="chat-action" onClick={() => void refresh()}>重试读取</button></div>
      : <div className="loading"><LoaderCircle className="spin" />正在读取 Run…</div>;
  }
  return <RunWorkbench
    snapshot={activity.snapshot}
    timeline={{ events: activity.events, lastSequence: activity.events.at(-1)?.sequence ?? 0, needsRefresh: false }}
    initialNodeId={target.nodeId}
    initialAttemptId={target.attemptId}
    attemptResults={activity.results}
    onRefresh={() => void refresh()}
    onCancel={() => void api.cancelRun(target.runId).then(() => refresh()).catch((reason) => onError(String(reason)))}
    onReveal={() => void api.revealWorkspace(target.runId).catch((reason) => onError(String(reason)))}
  />;
}

type RunWorkbenchProps = {
  snapshot: RunSnapshot;
  timeline: TimelineState;
  initialNodeId?: string;
  initialAttemptId?: string;
  attemptResults?: AttemptResult[];
  onRefresh: () => void;
  onCancel: () => void;
  onReveal: () => void;
};

export function RunWorkbench({
  snapshot, timeline, initialNodeId, initialAttemptId, attemptResults = [], onRefresh, onCancel, onReveal,
}: RunWorkbenchProps) {
  const [selectedNode, setSelectedNode] = useState(initialNodeId ?? snapshot.nodes.find((node) => node.state === "running")?.id ?? snapshot.nodes[0]?.id);
  const [attemptId, setAttemptId] = useState(initialAttemptId);
  const node = snapshot.nodes.find((item) => item.id === selectedNode) ?? snapshot.nodes[0];
  const attempts = attemptReplies(snapshot, timeline.events, attemptResults).filter((reply) => reply.nodeId === node?.id);
  const exactAttempt = attempts.find((reply) => reply.attemptId === attemptId);
  const nodeEvents = timeline.events.filter((event) => event.node_id === node?.id && (!attemptId || event.attempt_id === attemptId));
  const nodeProgress = node ? progressForNode(timeline.events, node.id, attemptId) : [];
  const nodeState = exactAttempt?.state ?? node?.state ?? "pending";
  const result = attemptId ? exactAttempt?.result ?? (node?.result?.attemptId === attemptId ? node.result : null) : node?.result;
  const consultations = snapshot.consultations.filter((item) => item.sourceNodeId === node?.id && (!attemptId || item.sourceAttemptId === attemptId));
  const capabilityLabel = node ? capabilityDisplayName(snapshot.capabilityConfigurations[node.key], node.key) : "—";
  const binding = node ? snapshot.agentBindings[node.key] : undefined;
  const providerIdentity = binding ? `${providerLabel(binding.providerKind)} · ${binding.providerKind.replaceAll("_", "-")}` : "历史配置";
  const inspector = <section className="panel inspector">
    <div className="panel-title"><div><span>节点检查器</span><small>{capabilityLabel}</small></div></div>
    {node ? <>
      <div className="inspect-state"><span className={`status-dot ${nodeState}`} /><strong>{capabilityLabel} · {runStateLabel(nodeState)}</strong><code>{node.id}</code></div>
      {(attempts.length > 1 || attemptId) && <label className="inspector-attempt">选择执行
        <select value={attemptId ?? ""} onChange={(event) => setAttemptId(event.target.value || undefined)}>
          <option value="">最新执行</option>
          {attempts.map((attempt, index) => <option key={attempt.attemptId} value={attempt.attemptId}>第 {index + 1} 次 · {runStateLabel(attempt.state)}</option>)}
        </select>
      </label>}
      <div className="inspect-section agent-output-section"><label>Agent 实时输出</label><AgentLiveOutput capability={capabilityLabel} provider={providerIdentity} state={nodeState} progress={nodeProgress} /></div>
      {result ? <>
        <div className="result-meta"><MetaItem label="Conversation" value={result.threadId} /><MetaItem label="Attempt" value={result.attemptId} /><MetaItem label="Result Artifact" value={result.resultArtifactId} />{result.changesetArtifactId && <MetaItem label="ChangeSet" value={result.changesetArtifactId} />}</div>
        <div className="inspect-section output-section"><label>结构化结果</label><ResultSummary output={result.output} /><details><summary>查看原始 JSON</summary><pre>{JSON.stringify(result.output, null, 2)}</pre></details></div>
      </> : <div className="waiting-result"><LoaderCircle className={nodeState === "running" ? "spin" : ""} size={17} /><div><strong>尚无结构化结果</strong><span>{nodeState === "running" ? `${capabilityLabel} 正在执行，完成后会在此显示结果和 Artifact。` : "节点成功完成后，结果会显示在这里。"}</span></div></div>}
      <div className="inspect-section"><label>下游咨询</label>{consultations.map((item) => <div className="consultation-card" key={item.id}><strong>{item.targetCapability} · {item.decision === "approved" ? "认可" : "要求修改"} · 第 {item.round + 1} 轮</strong><p>{item.summary}</p>{item.suggestions.map((suggestion) => <p key={suggestion}>建议：{suggestion}</p>)}<code>{item.threadId}</code></div>)}{!consultations.length && <p className="empty-copy">暂无咨询结果。</p>}</div>
      <div className="inspect-section"><label>运行记录</label>{nodeEvents.length ? nodeEvents.map((event) => <div className="compact-event" key={event.sequence}><span>#{event.sequence} · {event.event_type}</span>{Object.keys(event.payload).length > 0 && <pre>{JSON.stringify(event.payload, null, 2)}</pre>}</div>) : <p className="empty-copy">该节点还没有事件。</p>}</div>
    </> : null}
  </section>;
  const timelinePanel = <section className="panel timeline-panel"><div className="panel-title"><div><span>运行时间线</span><small>{timeline.events.length} 个持久化事件</small></div><span className="sequence">SEQ {timeline.lastSequence}</span></div><div className="timeline">{timeline.events.map((event) => <EventRow key={event.sequence} event={event} />)}{timeline.events.length === 0 && <p className="empty-copy">等待 Runtime 事件……</p>}</div></section>;
  return <div className="run-view">
    <header className="run-header"><div><div className="crumb"><span>Runs</span><ChevronRight size={14} />{snapshot.id.slice(0, 8)}</div><h1>{snapshot.goal}</h1><div className="run-meta"><span className={`state-pill ${snapshot.state}`}><Circle size={8} fill="currentColor" />{runStateLabel(snapshot.state, snapshot.outcome)}</span><span>{snapshot.repository}</span>{snapshot.team && <span>团队：{snapshot.team.name} · v{snapshot.team.revision}</span>}<code>{snapshot.id}</code></div></div><RunHeaderActions workspaceAvailable={Boolean(snapshot.workspace)} cancellable={isActive(snapshot.state)} onRefresh={onRefresh} onReveal={onReveal} onCancel={onCancel} /></header>
    <section className="node-strip" aria-label="能力进度">{snapshot.nodes.map((item, index) => { const binding = snapshot.agentBindings[item.key]; return <button key={item.id} className={`${item.state} ${selectedNode === item.id ? "selected" : ""}`} onClick={() => { setSelectedNode(item.id); setAttemptId(undefined); }}><span className="node-index">{item.state === "succeeded" ? <Check size={15} /> : item.state === "running" ? <LoaderCircle className="spin" size={15} /> : index + 1}</span><CapabilityIcon capability={item.key} icon={snapshot.capabilityConfigurations[item.key]?.icon} size={18} /><span><strong>{capabilityDisplayName(snapshot.capabilityConfigurations[item.key], item.key)}</strong><small>{runStateLabel(item.state)} · {binding ? `${binding.displayName} (${binding.providerKind})` : "历史配置"}</small></span></button>; })}</section>
    {snapshot.team?.graph.mode === "flow" ? <FlowDeliverySwimlane members={flowLaneMembers(snapshot.team, snapshot.capabilityConfigurations)} deliveries={snapshot.flowDeliveries ?? []} stepLimit={snapshot.flowStepLimit ?? 24} /> : snapshot.team?.graph.mode === "routed"
      ? <RoutingProgress snapshot={snapshot} events={timeline.events} results={attemptResults} />
      : snapshot.team && <ConsultationProgress snapshot={snapshot} />}
    <RunSplitPane inspector={inspector} timeline={timelinePanel} />
  </div>;
}

function ConsultationProgress({ snapshot }: { snapshot: RunSnapshot }) {
  const team = snapshot.team;
  if (!team) return null;
  return <section className="panel team-run-panel"><div className="panel-title"><div><span>审阅进度</span><small>咨询与主任务分开；每条边都必须认可当前上游结果</small></div></div><div className="team-run-edges">{team.graph.edges.map((edge) => <span key={`${edge.from}-${edge.to}`}>{edge.from} → {edge.to} · {consultationEdgeState(snapshot, edge)}</span>)}</div></section>;
}

function MetaItem({ label, value }: { label: string; value: string }) {
  return <div><span>{label}</span><code title={value}>{value}</code></div>;
}

function ResultSummary({ output }: { output: Record<string, unknown> }) {
  const preferred = ["status", "summary_markdown", "summary", "design", "implementation", "review", "notes", "verdict"];
  const entries = preferred.filter((key) => output[key] !== undefined).map((key) => [key, output[key]] as const);
  if (entries.length === 0) return null;
  return <div className="result-summary">{entries.map(([key, value]) => <div key={key}><span>{key}</span><p>{typeof value === "string" ? value : JSON.stringify(value, null, 2)}</p></div>)}</div>;
}

function EventRow({ event }: { event: RunEvent }) {
  const time = new Date(event.created_at).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", second: "2-digit" });
  return <div className="event-row"><div className="event-rail"><span /><i /></div><div className="event-body"><div><strong>{event.event_type.replaceAll(".", " · ")}</strong><time>{time}</time></div>{Object.keys(event.payload).length > 0 && <code>{JSON.stringify(event.payload)}</code>}</div></div>;
}
