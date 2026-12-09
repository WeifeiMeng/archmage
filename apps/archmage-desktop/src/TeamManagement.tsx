import { useEffect, useState } from "react";
import { isTauri } from "@tauri-apps/api/core";
import { confirm } from "@tauri-apps/plugin-dialog";
import { Plus, RefreshCw, Save } from "lucide-react";
import { api } from "./api";
import { CapabilityIcon } from "./CapabilityIcon";
import { ManagementHero, PageMetric } from "./ManagementHero";
import { teamSummary } from "./managementLayout";
import { BUILT_IN_CAPABILITIES, capabilityDisplayName, isBuiltInCapability, teamModeLabel, type CapabilityKey, type CapabilityManagementSnapshot, type Team, type TeamGraph } from "./model";
import { isTeamDirty, MAX_ROUTED_TEAM_MEMBERS, routedTeamGraph, teamGraphIssue, toggleTeamCapability, toggleTeamEdge } from "./teamGraph";
import "./teams.css";

function FixedFlowSettings({ graph, nameFor, disabled, onChange }: {
  graph: TeamGraph;
  nameFor: (key: CapabilityKey) => string;
  disabled: boolean;
  onChange: (graph: TeamGraph) => void;
}) {
  const members = graph.nodes.map((node) => node.capability);
  return <details className="team-fixed-flow">
    <summary>固定消息流设置</summary>
    <div className="team-endpoints">
      <label>入口能力<select value={graph.entry ?? ""} disabled={disabled}
        onChange={(event) => onChange({ ...graph, entry: (event.target.value || null) as CapabilityKey | null })}>
        <option value="">请选择</option>
        {members.map((key) => <option key={key} value={key}>{nameFor(key)}</option>)}
      </select></label>
      <label>完成信号能力<select value={graph.terminal ?? ""} disabled={disabled}
        onChange={(event) => onChange({ ...graph, terminal: (event.target.value || null) as CapabilityKey | null })}>
        <option value="">请选择</option>
        {members.map((key) => <option key={key} value={key}>{nameFor(key)}</option>)}
      </select></label>
    </div>
    <fieldset className="team-flow-routes" disabled={disabled}>
      <legend>允许的消息路线</legend>
      {members.flatMap((from) => members.filter((to) => to !== from).map((to) =>
        <label key={`${from}-${to}`}><input type="checkbox" checked={graph.edges.some((edge) => edge.from === from && edge.to === to)}
          onChange={() => onChange(toggleTeamEdge(graph, { from, to }))} />{nameFor(from)} → {nameFor(to)}</label>,
      ))}
    </fieldset>
  </details>;
}

export function TeamManagement({ onError, onDirtyChange }: { onError: (message: string) => void; onDirtyChange: (dirty: boolean) => void }) {
  const [teams, setTeams] = useState<Team[]>([]);
  const [capabilities, setCapabilities] = useState<CapabilityManagementSnapshot | null>(null);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [name, setName] = useState("");
  const [graph, setGraph] = useState<TeamGraph | null>(null);
  const [busy, setBusy] = useState(false);
  const [loading, setLoading] = useState(true);
  const [message, setMessage] = useState("");
  const selected = teams.find((team) => team.id === selectedId);
  const dirty = isTeamDirty(selected, name, graph);

  useEffect(() => onDirtyChange(dirty), [dirty, onDirtyChange]);

  const desktop = isTauri();

  function select(team: Team | undefined) {
    setSelectedId(team?.id ?? null);
    setName(team?.name ?? "");
    setGraph(team?.graph ?? null);
    setMessage("");
  }

  useEffect(() => {
    if (!desktop) return;
    let active = true;
    api.listTeams().then((items) => {
      if (!active) return;
      setTeams(items);
      select(items[0]);
    }).catch((reason) => {
      if (!active) return;
      onError(String(reason));
      setMessage(`读取团队失败：${String(reason)}`);
    }).finally(() => { if (active) setLoading(false); });
    api.getCapabilityManagement().then((snapshot) => {
      if (active) setCapabilities(snapshot);
    }).catch((reason) => { if (active) onError(String(reason)); });
    return () => { active = false; };
  }, [desktop, onError]);

  async function choose(team: Team) {
    if (dirty && !await confirm("当前团队有未保存修改，确定放弃吗？", { title: "切换团队", kind: "warning" })) return;
    select(team);
  }

  async function create() {
    if (dirty && !await confirm("当前团队有未保存修改，确定放弃并创建新团队吗？", { title: "创建团队", kind: "warning" })) return;
    setSelectedId(null);
    setName("新团队");
    setGraph(routedTeamGraph());
    setMessage("");
  }

  async function convert() {
    if (!graph || !await confirm("保存后，新 Run 将使用动态路由。已有 Run 仍按其团队快照执行。", {
      title: "转换为动态路由", kind: "warning",
    })) return;
    setGraph(routedTeamGraph(graph.nodes));
    setMessage("保存团队以启用动态路由。");
  }

  async function refresh() {
    if (dirty && !await confirm("重新加载会放弃未保存修改，确定继续吗？", { title: "刷新团队", kind: "warning" })) return;
    setBusy(true);
    try {
      const items = await api.listTeams();
      setTeams(items);
      select(items.find((item) => item.id === selectedId) ?? items[0]);
      setCapabilities(await api.getCapabilityManagement());
    } catch (reason) {
      onError(String(reason));
      setMessage(`刷新失败：${String(reason)}`);
    } finally {
      setBusy(false);
    }
  }

  const editable = graph?.mode === "routed" || graph?.mode === "flow";
  const issue = editable && graph ? teamGraphIssue(graph) : null;
  async function save() {
    if (!graph || !editable || issue || !name.trim() || !dirty || busy) return;
    setBusy(true);
    setMessage("");
    try {
      const saved = selected ? await api.saveTeam(selected.id, selected.revision, name.trim(), graph) : await api.createTeam(name.trim(), graph);
      setTeams((items) => selected ? items.map((item) => item.id === saved.id ? saved : item) : [...items, saved]);
      select(saved);
      setMessage("团队已保存。");
    } catch (reason) {
      onError(String(reason));
      setMessage(`保存失败：${String(reason)}`);
    } finally {
      setBusy(false);
    }
  }

  const configurationFor = (key: CapabilityKey) => capabilities?.configurations.find((item) => item.key === key);
  const nameFor = (key: CapabilityKey) => capabilityDisplayName(configurationFor(key), key);
  const metrics = graph ? teamSummary(graph) : null;
  const selectedKeys = new Set(graph?.nodes.map((node) => node.capability) ?? []);
  const memberKeys = graph?.mode === "routed" ? [...new Set<CapabilityKey>([
    ...BUILT_IN_CAPABILITIES,
    ...(capabilities?.configurations.filter((item) => !isBuiltInCapability(item.key)).map((item) => item.key) ?? []),
    ...selectedKeys,
  ])] : BUILT_IN_CAPABILITIES;
  const memberLimit = graph?.mode === "routed" ? MAX_ROUTED_TEAM_MEMBERS : BUILT_IN_CAPABILITIES.length;
  const description = graph?.mode === "flow" ? "配置团队成员和固定交付方向。已接入大模型时，新对话任务会按成员职责动态分配。"
    : graph && graph.mode !== "routed" ? "查看使用历史咨询模式的团队成员。"
    : "选择成员。Archmage 根据任务和已完成的交付选择下一位执行者。";

  return <section className="teams-view">
    <ManagementHero
      eyebrow="TEAM MANAGEMENT"
      title="团队管理"
      description={description}
      actions={desktop && <>
        <button onClick={() => void create()} disabled={loading || busy}><Plus size={16} />创建团队</button>
        <button className="team-refresh-button" aria-label="刷新团队" title="刷新团队" onClick={() => void refresh()} disabled={loading || busy}><RefreshCw size={16} /></button>
      </>}
      summary={desktop && <>
        <label className="team-hero-selector">当前团队
          <select value={selectedId ?? "new"} disabled={loading || busy || teams.length === 0} onChange={(event) => {
            const team = teams.find((item) => item.id === event.target.value);
            if (team) void choose(team);
          }}>
            <option value="new" disabled>{graph ? "新团队（未保存）" : "请选择团队"}</option>
            {teams.map((team) => <option key={team.id} value={team.id}>{team.name} · {teamModeLabel(team.graph.mode)}</option>)}
          </select>
        </label>
        {metrics && <>
          <PageMetric label="团队模式" value={metrics.modeLabel} />
          <PageMetric label="团队成员" value={metrics.capabilities} />
          {graph?.mode === "flow" && <PageMetric label="消息路线" value={metrics.routes} />}
        </>}
      </>}
    />
    {!desktop ? <div className="cap-feedback">请在 Archmage 桌面应用中管理团队。</div>
      : !graph ? <div className="cap-feedback" role="status">{loading ? "正在读取团队…" : message || "还没有团队。"}</div>
      : <>
        <div className="team-workspace">
          <section className="team-config-panel">
            <div className="team-name-row">
              <div className="team-name-field"><label htmlFor="team-name">团队名称</label><input id="team-name" value={name} disabled={busy || !editable} onChange={(event) => setName(event.target.value)} maxLength={80} /></div>
              {graph.mode !== "routed" && <button type="button" className="team-copy-button" disabled={busy} onClick={() => void convert()}>转换为动态路由</button>}
            </div>
            <div className="team-members">
              <div className="team-panel-heading"><h2>成员</h2><span aria-label={`已选 ${selectedKeys.size} 位成员，最多 ${memberLimit} 位`}>{selectedKeys.size} / {memberLimit}</span></div>
              <div className="team-member-list">
                {memberKeys.map((key) => {
                  const configuration = configurationFor(key);
                  const agent = capabilities?.instances.find((item) => item.id === configuration?.agentInstanceId);
                  const checked = selectedKeys.has(key);
                  return <label key={key}>
                    <input type="checkbox" aria-label={nameFor(key)} checked={checked} disabled={busy || !editable || !checked && selectedKeys.size >= memberLimit}
                      onChange={() => setGraph(toggleTeamCapability(graph, key))} />
                    <CapabilityIcon capability={key} icon={configuration?.icon} size={17} />
                    <span className="team-member-copy">
                      <strong>{nameFor(key)}</strong>
                      {configuration?.description && <span>{configuration.description}</span>}
                    </span>
                    {agent && <small className="team-member-agent">{agent.displayName}{agent.enabled ? "" : " · 已停用"}</small>}
                    {capabilities && !agent && <small className="team-member-agent">未绑定 Agent</small>}
                  </label>;
                })}
              </div>
            </div>
            {graph.mode === "flow" && <FixedFlowSettings graph={graph} nameFor={nameFor} disabled={busy} onChange={setGraph} />}
          </section>
        </div>
        <div className="teams-footer">
          <span role="status">{issue || message}</span>
          <button onClick={() => void save()} disabled={busy || !editable || !dirty || !name.trim() || !!issue}><Save size={16} />保存团队</button>
        </div>
      </>}
  </section>;
}
