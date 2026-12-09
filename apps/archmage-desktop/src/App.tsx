import { useEffect, useRef, useState } from "react";
import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { confirm } from "@tauri-apps/plugin-dialog";
import { ChevronRight, Circle, LoaderCircle } from "lucide-react";
import { api } from "./api";
import { AgentManagement } from "./AgentManagement";
import { CapabilityManagement } from "./CapabilityManagement";
import { TeamManagement } from "./TeamManagement";
import { RoutingProgress } from "./RoutingProgress";
import { ArchmageLlmSettings } from "./ArchmageLlmSettings";
import { SettingsView } from "./SettingsView";
import { SettingsShell } from "./SettingsShell";
import { RunHeaderActions } from "./RunHeaderActions";
import { FlowDeliverySwimlane } from "./FlowDeliverySwimlane";
import { ChatHome } from "./ChatHome";
import { runStateLabel, type AttemptResult, type RunTarget } from "./chatModel";
import { useRunActivity } from "./useRunActivity";
import { flowLaneMembers } from "./flowDelivery";
import { consultationEdgeState, shouldConfirmTeamExit } from "./teamGraph";
import { applyTheme, DEFAULT_THEME, persistTheme, type Theme } from "./theme";
import "./agents.css";
import "./capabilities.css";
import "./blocked.css";
import {
  isActive,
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
      detail={detail && view === "runs" ? <RunDetails key={detail.runId} target={detail} onError={setError} /> : undefined}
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
    attemptResults={activity.results}
    onRefresh={() => void refresh()}
    onCancel={() => void api.cancelRun(target.runId).then(() => refresh()).catch((reason) => onError(String(reason)))}
    onReveal={() => void api.revealWorkspace(target.runId).catch((reason) => onError(String(reason)))}
  />;
}

type RunWorkbenchProps = {
  snapshot: RunSnapshot;
  timeline: TimelineState;
  attemptResults?: AttemptResult[];
  onRefresh: () => void;
  onCancel: () => void;
  onReveal: () => void;
};

export function RunWorkbench({
  snapshot, timeline, attemptResults = [], onRefresh, onCancel, onReveal,
}: RunWorkbenchProps) {
  const timelinePanel = <section className="panel timeline-panel"><div className="panel-title"><div><span>运行时间线</span><small>{timeline.events.length} 个持久化事件</small></div><span className="sequence">SEQ {timeline.lastSequence}</span></div><div className="timeline">{timeline.events.map((event) => <EventRow key={event.sequence} event={event} />)}{timeline.events.length === 0 && <p className="empty-copy">等待 Runtime 事件……</p>}</div></section>;
  return <div className="run-view">
    <header className="run-header"><div><div className="crumb"><span>Runs</span><ChevronRight size={14} />{snapshot.id.slice(0, 8)}</div><h1>{snapshot.goal}</h1><div className="run-meta"><span className={`state-pill ${snapshot.state}`}><Circle size={8} fill="currentColor" />{runStateLabel(snapshot.state, snapshot.outcome)}</span><span>{snapshot.repository}</span>{snapshot.team && <span>团队：{snapshot.team.name} · v{snapshot.team.revision}</span>}<code>{snapshot.id}</code></div></div><RunHeaderActions workspaceAvailable={Boolean(snapshot.workspace)} cancellable={isActive(snapshot.state)} onRefresh={onRefresh} onReveal={onReveal} onCancel={onCancel} /></header>
    {snapshot.team?.graph.mode === "flow" ? <FlowDeliverySwimlane members={flowLaneMembers(snapshot.team, snapshot.capabilityConfigurations)} deliveries={snapshot.flowDeliveries ?? []} stepLimit={snapshot.flowStepLimit ?? 24} /> : snapshot.team?.graph.mode === "routed"
      ? <RoutingProgress snapshot={snapshot} events={timeline.events} results={attemptResults} />
      : snapshot.team && <ConsultationProgress snapshot={snapshot} />}
    {timelinePanel}
  </div>;
}

function ConsultationProgress({ snapshot }: { snapshot: RunSnapshot }) {
  const team = snapshot.team;
  if (!team) return null;
  return <section className="panel team-run-panel"><div className="panel-title"><div><span>审阅进度</span><small>咨询与主任务分开；每条边都必须认可当前上游结果</small></div></div><div className="team-run-edges">{team.graph.edges.map((edge) => <span key={`${edge.from}-${edge.to}`}>{edge.from} → {edge.to} · {consultationEdgeState(snapshot, edge)}</span>)}</div></section>;
}

function EventRow({ event }: { event: RunEvent }) {
  const time = new Date(event.created_at).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", second: "2-digit" });
  return <div className="event-row"><div className="event-rail"><span /><i /></div><div className="event-body"><div><strong>{event.event_type.replaceAll(".", " · ")}</strong><time>{time}</time></div>{Object.keys(event.payload).length > 0 && <code>{JSON.stringify(event.payload)}</code>}</div></div>;
}
