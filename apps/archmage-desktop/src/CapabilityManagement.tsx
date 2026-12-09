import { useEffect, useRef, useState } from "react";
import { isTauri } from "@tauri-apps/api/core";
import { confirm } from "@tauri-apps/plugin-dialog";
import { BookOpen, Check, CircleAlert, Info, LoaderCircle, Plus, RefreshCw, Save, Trash2, Wrench } from "lucide-react";
import { api } from "./api";
import { CapabilityCreateDialog } from "./CapabilityCreateDialog";
import { CapabilityAgentOptions, CapabilityIconField, CapabilityWorkspaceField } from "./CapabilityFields";
import { CapabilityIcon } from "./CapabilityIcon";
import { ManagementHero } from "./ManagementHero";
import {
  BUILT_IN_CAPABILITIES,
  capabilityDraft,
  connectionLabel,
  isBuiltInCapability,
  isCapabilityDirty,
  isSupportedProvider,
  type CapabilityConfiguration,
  type CapabilityConfigurationInput,
  type CapabilityKey,
  type CapabilityManagementSnapshot,
} from "./model";

export function CapabilityManagement({ onError, onDirtyChange }: { onError: (message: string) => void; onDirtyChange: (dirty: boolean) => void }) {
  const [snapshot, setSnapshot] = useState<CapabilityManagementSnapshot | null>(null);
  const [selected, setSelected] = useState<CapabilityKey | null>(null);
  const [draft, setDraft] = useState<CapabilityConfigurationInput | null>(null);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<string | null>(null);
  const [creating, setCreating] = useState(false);
  const createButton = useRef<HTMLButtonElement>(null);

  function applySnapshot(next: CapabilityManagementSnapshot, preferred: CapabilityKey | null) {
    const configuration = next.configurations.find((item) => item.key === preferred)
      ?? next.configurations.find((item) => item.key === "designer") ?? next.configurations[0];
    setSnapshot(next);
    setSelected(configuration?.key ?? null);
    setDraft(configuration ? capabilityDraft(configuration) : null);
  }

  async function reload() {
    setBusy(true);
    try {
      const next = await api.getCapabilityManagement();
      applySnapshot(next, selected);
      setMessage(null);
    } catch (reason) {
      setMessage(`读取能力配置失败：${String(reason)}`);
      onError(String(reason));
    } finally {
      setBusy(false);
    }
  }

  useEffect(() => {
    if (!isTauri()) return;
    let active = true;
    api.getCapabilityManagement().then((next) => {
      if (active) applySnapshot(next, null);
    }).catch((reason) => {
      if (!active) return;
      setMessage(`读取能力配置失败：${String(reason)}`);
      onError(String(reason));
    });
    return () => { active = false; };
  }, [onError]);

  const saved = snapshot?.configurations.find((item) => item.key === selected);
  const dirty = !!saved && !!draft && isCapabilityDirty(saved, draft);
  useEffect(() => { onDirtyChange(dirty); }, [dirty, onDirtyChange]);
  const instance = snapshot?.instances.find((item) => item.id === draft?.agentInstanceId);
  const availableInstances = snapshot?.instances.filter((item) => item.enabled && isSupportedProvider(item.providerKind)) ?? [];
  const canBind = !!instance?.enabled && isSupportedProvider(instance.providerKind);
  const custom = !!saved && !isBuiltInCapability(saved.key);
  const canSave = canBind && (!custom || (!!draft?.displayName.trim() && !!draft.description.trim()));

  async function select(configuration: CapabilityConfiguration) {
    const key = configuration.key;
    if (key === selected || !snapshot) return;
    if (dirty && !await confirm("当前能力有未保存的修改，确定放弃吗？", { title: "切换能力", kind: "warning" })) return;
    setSelected(key);
    setDraft(capabilityDraft(configuration));
    setMessage(null);
  }

  async function refresh() {
    if (dirty && !await confirm("重新加载会放弃当前未保存的修改，确定继续吗？", { title: "刷新能力", kind: "warning" })) return;
    await reload();
  }

  async function openCreate() {
    if (dirty && !await confirm("创建新能力后将切换到新配置，确定放弃当前未保存的修改吗？", { title: "新建能力", kind: "warning" })) return;
    setCreating(true);
  }

  async function save() {
    if (!saved || !draft || !dirty || !canSave) return;
    setBusy(true);
    setMessage(null);
    try {
      const input = custom ? { ...draft, displayName: draft.displayName.trim(), description: draft.description.trim() } : draft;
      const next = await api.saveCapabilityConfiguration(input);
      applySnapshot(next, selected);
      setMessage("能力配置已保存，仅影响之后创建的 Run。");
    } catch (reason) {
      const detail = String(reason);
      setMessage(detail.includes("refresh and retry") ? "配置已在别处更新。请刷新后重新编辑。" : `保存失败：${detail}`);
      onError(detail);
    } finally {
      setBusy(false);
    }
  }

  const hero = <ManagementHero
    title="能力管理"
    description="配置团队成员的职责、执行 Agent 和工作指引。"
    actions={snapshot && <>
      <button type="button" title="重新加载能力" aria-label="重新加载能力" disabled={busy} onClick={refresh}><RefreshCw size={16} /></button>
      <button ref={createButton} type="button" className="cap-primary-button" disabled={busy} onClick={openCreate}><Plus size={17} />新建能力</button>
    </>}
  />;

  if (!isTauri()) return <section className="capabilities-view">{hero}<div className="cap-feedback">请在 Archmage 桌面应用中查看 Agent 绑定。</div></section>;
  if (!snapshot) return <section className="capabilities-view">{hero}<div className="cap-feedback">{message ? <CircleAlert size={18} /> : <LoaderCircle className="spin" size={18} />}{message ?? "正在读取能力配置…"}{message && !busy && <button type="button" onClick={reload}>重试</button>}</div></section>;

  const configurations = [
    ...BUILT_IN_CAPABILITIES.flatMap((key) => snapshot.configurations.filter((item) => item.key === key)),
    ...snapshot.configurations.filter((item) => !isBuiltInCapability(item.key)),
  ];
  return <section className="capabilities-view">
    {hero}
    {creating && <CapabilityCreateDialog instances={availableInstances} trigger={createButton}
      onDismiss={() => setCreating(false)} onCreated={(configuration) => {
        applySnapshot({ ...snapshot, configurations: [...snapshot.configurations, configuration] }, configuration.key);
        setMessage("能力已创建。");
        setCreating(false);
      }} />}
    <div className="capability-workspace">
      {configurations.length > 0 ? <div className="capability-list" role="group" aria-label="能力列表">
        {configurations.map((configuration) => {
          const { key, icon, displayName } = configuration;
          const agent = snapshot.instances.find((item) => item.id === configuration.agentInstanceId);
          const active = selected === key;
          return <button key={key} type="button" aria-pressed={active} disabled={busy} onClick={() => select(configuration)}>
            <span className="capability-list-icon"><CapabilityIcon capability={key} icon={icon} size={18} /></span>
            <span className="capability-list-copy">
              <strong title={displayName}>{displayName}</strong>
              <small title={agent?.displayName}>{agent?.displayName ?? "Agent 未绑定"}</small>
            </span>
            {active && <Check className="capability-selected-mark" size={14} aria-hidden="true" />}
          </button>;
        })}
      </div> : <div className="cap-feedback">还没有能力。</div>}
      {saved && draft && <article className="cap-editor" key={selected} aria-labelledby="cap-editor-title">
        <header className="cap-editor-heading">
          <span className="cap-editor-icon"><CapabilityIcon capability={saved.key} icon={draft.icon} size={26} /></span>
          <div className="cap-editor-identity">
            <h2 id="cap-editor-title">{saved.displayName}</h2>
            {saved.description && <p>{saved.description}</p>}
          </div>
        </header>
        <div className="cap-editor-body">
          {custom && <div className="cap-custom-fields">
            <label className="cap-form-field">
              <span>能力名称</span>
              <input disabled={busy} maxLength={80} value={draft.displayName}
                onChange={(event) => setDraft({ ...draft, displayName: event.target.value })} />
            </label>
            <CapabilityWorkspaceField value={draft.workspaceAccess ?? "read_only"} disabled={busy}
              onChange={(workspaceAccess) => setDraft({ ...draft, workspaceAccess })} />
            <label className="cap-form-field cap-description-field">
              <span>职责描述</span>
              <textarea required disabled={busy} rows={3} maxLength={500} value={draft.description}
                onChange={(event) => setDraft({ ...draft, description: event.target.value })} />
            </label>
          </div>}
          <div className="cap-profile">
            <CapabilityIconField capability={saved.key} value={draft.icon} disabled={busy}
              onChange={(icon) => setDraft({ ...draft, icon })} />
            <div className="cap-agent">
              <label htmlFor="cap-execution-agent">执行 Agent</label>
              <select id="cap-execution-agent" disabled={busy} value={draft.agentInstanceId}
                onChange={(event) => setDraft({ ...draft, agentInstanceId: event.target.value })}>
                {!availableInstances.some((item) => item.id === draft.agentInstanceId) && <option value={draft.agentInstanceId} disabled>{instance ? `${instance.displayName} · 已禁用` : "当前绑定不可用"}</option>}
                <CapabilityAgentOptions instances={availableInstances} />
              </select>
              {instance && canBind ? <p className="cap-agent-status"><i data-state={instance.connectionState} aria-hidden="true" />{connectionLabel(instance.connectionState)}</p>
                : <p className="cap-field-help">请在 Agent 管理中添加或启用实例。</p>}
            </div>
          </div>
          <div className="cap-instructions">
            <label htmlFor="cap-instructions">补充提示词</label>
            <p id="cap-instructions-help" className="cap-field-help">用来说明工作风格、侧重点或交付偏好。</p>
            <textarea id="cap-instructions" aria-describedby="cap-instructions-help" disabled={busy} rows={4} maxLength={8000}
              value={draft.extraInstructions} onChange={(event) => setDraft({ ...draft, extraInstructions: event.target.value })}
              placeholder="例如，优先覆盖边界场景，并说明每项验证的结果。" />
          </div>
          <div className="cap-guidance-grid">
            {(["skills", "tools"] as const).map((field) => {
              const Icon = field === "skills" ? BookOpen : Wrench;
              const name = field === "skills" ? "Skills" : "Tools";
              return <section className="cap-guidance" key={field}>
                <div className="cap-guidance-header">
                  <h3><Icon size={17} aria-hidden="true" />{name}</h3>
                  <button type="button" aria-label={`添加 ${name}`} disabled={busy || draft[field].length >= 16}
                    onClick={() => setDraft({ ...draft, [field]: [...draft[field], { name: "", purpose: "" }] })}><Plus size={15} />添加</button>
                </div>
                {draft[field].length === 0 ? <p className="cap-guidance-empty">尚未添加 {name}</p> : draft[field].map((item, index) => <div className="cap-guidance-row" key={`${field}-${index}`}>
                  <input disabled={busy} aria-label={`${field} ${index + 1} 名称`} placeholder={field === "skills" ? "例如 brainstorming" : "例如 web_search"} maxLength={80} value={item.name}
                    onChange={(event) => setDraft({ ...draft, [field]: draft[field].map((entry, entryIndex) => entryIndex === index ? { ...entry, name: event.target.value } : entry) })} />
                  <button type="button" disabled={busy} aria-label={`移除 ${field} ${item.name || index + 1}`}
                    onClick={() => setDraft({ ...draft, [field]: draft[field].filter((_, entryIndex) => entryIndex !== index) })}><Trash2 size={16} /></button>
                  <textarea disabled={busy} aria-label={`${field} ${index + 1} 用途`} placeholder="说明如何辅助当前角色" rows={2} maxLength={500} value={item.purpose}
                    onChange={(event) => setDraft({ ...draft, [field]: draft[field].map((entry, entryIndex) => entryIndex === index ? { ...entry, purpose: event.target.value } : entry) })} />
                </div>)}
              </section>;
            })}
          </div>
          <p className="cap-advisory"><Info size={15} aria-hidden="true" />Skills 和 Tools 作为 Agent 的工作指引，实际可用项由执行环境决定。</p>
        </div>
        <footer className="cap-editor-actions">
          {message ? <p className={`cap-message ${message.startsWith("能力配置已保存") || message === "能力已创建。" ? "success" : "error"}`} role="status">{message}</p>
            : <p>{dirty ? "有未保存的修改" : "配置修改将在新 Run 生效"}</p>}
          <button type="button" disabled={busy || !dirty || !canSave} onClick={save}>{busy ? <LoaderCircle className="spin" size={16} /> : <Save size={16} />}保存能力</button>
        </footer>
      </article>}
    </div>
  </section>;
}
