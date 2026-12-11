import { useEffect, useMemo, useRef, useState } from "react";
import { isTauri } from "@tauri-apps/api/core";
import { confirm } from "@tauri-apps/plugin-dialog";
import { openUrl } from "@tauri-apps/plugin-opener";
import { Bot, Check, CheckCircle2, CircleAlert, Clipboard, Download, ExternalLink, KeyRound, LoaderCircle, Plus, RefreshCw, Save, Unplug, Wifi, X } from "lucide-react";
import { api } from "./api";
import { ManagementHero, PageMetric } from "./ManagementHero";
import { agentMetrics } from "./managementLayout";
import {
  agentInputIsComplete,
  installGuidanceFor,
  providerLabel,
  type AgentInstallGuidance,
  type AgentInstance,
  type AgentInstanceInput,
  type AgentManagementSnapshot,
  type AgentOnboardingProgress,
  type SupportedAgentProvider as SupportedProvider,
} from "./model";

type ProviderActionError = { message: string; install: boolean };

type ProviderTask = {
  stage: AgentOnboardingProgress["stage"] | "saving" | "authenticating";
  install?: boolean;
};

export function AgentManagement({ onError, onOpenCapabilities }: { onError: (message: string) => void; onOpenCapabilities: () => void }) {
  const [snapshot, setSnapshot] = useState<AgentManagementSnapshot | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [reload, setReload] = useState(0);
  const [tasks, setTasks] = useState<Partial<Record<SupportedProvider, ProviderTask>>>({});
  const [providerErrors, setProviderErrors] = useState<Partial<Record<SupportedProvider, ProviderActionError>>>({});
  const activeProviders = useRef(new Set<SupportedProvider>());
  const [addingProvider, setAddingProvider] = useState<SupportedProvider | null>(null);
  const [guidance, setGuidance] = useState<AgentInstallGuidance[]>([]);
  const [activeGuide, setActiveGuide] = useState<SupportedProvider | null>(null);
  const onErrorRef = useRef(onError);
  useEffect(() => { onErrorRef.current = onError; }, [onError]);

  function run(provider: SupportedProvider, task: ProviderTask, action: () => Promise<AgentManagementSnapshot>): Promise<boolean> {
    if (activeProviders.current.has(provider)) return Promise.resolve(false);
    activeProviders.current.add(provider);
    setTasks((current) => ({ ...current, [provider]: task }));
    setProviderErrors((current) => ({ ...current, [provider]: undefined }));
    return action().then((next) => {
      setSnapshot((current) => current ? {
        ...current,
        instances: [
          ...current.instances.filter((instance) => instance.providerKind !== provider),
          ...next.instances.filter((instance) => instance.providerKind === provider),
        ],
      } : next);
      return true;
    }).catch((reason) => {
      const message = String(reason);
      if (task.install || task.stage === "detecting") {
        setProviderErrors((current) => ({ ...current, [provider]: { message, install: Boolean(task.install) } }));
      } else {
        onErrorRef.current(message);
      }
      return false;
    }).finally(() => {
      activeProviders.current.delete(provider);
      setTasks((current) => ({ ...current, [provider]: undefined }));
    });
  }

  function onboard(provider: SupportedProvider, install: boolean, force: boolean) {
    return run(provider, { stage: install ? "installing" : "detecting", install }, () =>
      api.onboardAgent(provider, install, force));
  }

  useEffect(() => {
    if (!isTauri()) return;
    let disposed = false;
    const listener = api.listenAgentOnboardingProgress(({ providerKind, stage }) => {
      if (disposed) return;
      setTasks((current) => {
        const task = current[providerKind];
        if (!task || task.stage === "saving" || task.stage === "authenticating") return current;
        return { ...current, [providerKind]: { ...task, stage } };
      });
    }).catch(() => undefined);

    Promise.all([api.getAgentManagement(), listener]).then(([initial]) => {
      if (disposed) return;
      setSnapshot(initial);
      for (const { kind } of providerSections) void onboard(kind, false, false);
    }).catch((reason) => {
      if (!disposed) setLoadError(String(reason));
    });
    api.listAgentInstallGuidance().then((next) => {
      if (!disposed) setGuidance(next);
    }).catch((reason) => {
      if (!disposed) onErrorRef.current(String(reason));
    });

    return () => {
      disposed = true;
      void listener.then((unlisten) => unlisten?.());
    };
  }, [reload]);

  if (!isTauri()) return <section className="agents-view">
    <ManagementHero title="Agent 管理" description="管理本地 Agent 的安装、认证和连接。" />
    <div className="agent-preview-note">当前是浏览器预览。请在 Tauri 桌面窗口查看和验证真实 Agent 连接。</div>
  </section>;

  if (!snapshot) {
    if (loadError) return <div className="loading"><CircleAlert size={17} />无法读取 Agent 配置：{loadError}<button onClick={() => { setLoadError(null); setReload((current) => current + 1); }}>重试</button></div>;
    return <div className="loading"><LoaderCircle className="spin" />正在读取本地 Agent…</div>;
  }

  return <AgentManagementContent
    snapshot={snapshot}
    addingProvider={addingProvider}
    guidance={guidance}
    activeGuide={activeGuide}
    tasks={tasks}
    providerErrors={providerErrors}
    onOnboard={onboard}
    onCancelInstall={(provider) => { void api.cancelAgentOnboarding(provider).catch((reason) => onError(String(reason))); }}
    onAuthenticate={(provider, id, credential) => run(provider, { stage: "authenticating" }, () => api.authenticateAgent(id, credential))}
    onOpenGuidance={setActiveGuide}
    onCloseGuidance={() => setActiveGuide(null)}
    onToggleAdding={(provider) => setAddingProvider((current) => current === provider ? null : provider)}
    onRun={(provider, stage, action) => run(provider, { stage }, action)}
    onOpenCapabilities={onOpenCapabilities}
  />;
}

const providerSections: Array<{ kind: SupportedProvider; description: string; addLabel: string }> = [
  { kind: "codex", description: "Codex CLI 连接", addLabel: "添加 Codex" },
  { kind: "deepseek_harness", description: "官方 Python SDK 连接", addLabel: "添加 DeepSeek Harness" },
  { kind: "qoder", description: "本地 ACP Agent 连接", addLabel: "添加 Qoder" },
];

type AgentManagementContentProps = {
  snapshot: AgentManagementSnapshot;
  addingProvider: SupportedProvider | null;
  guidance: AgentInstallGuidance[];
  activeGuide: SupportedProvider | null;
  tasks?: Partial<Record<SupportedProvider, ProviderTask>>;
  providerErrors?: Partial<Record<SupportedProvider, ProviderActionError>>;
  onOnboard: (provider: SupportedProvider, install: boolean, force: boolean) => Promise<boolean>;
  onCancelInstall: (provider: SupportedProvider) => void;
  onAuthenticate: (provider: SupportedProvider, id: string, credential?: string) => Promise<boolean>;
  onOpenGuidance: (provider: SupportedProvider) => void;
  onCloseGuidance: () => void;
  onToggleAdding: (provider: SupportedProvider) => void;
  onRun: (provider: SupportedProvider, stage: ProviderTask["stage"], action: () => Promise<AgentManagementSnapshot>) => Promise<boolean>;
  onOpenCapabilities: () => void;
};

export function AgentManagementContent({
  snapshot, addingProvider, guidance, activeGuide, tasks, providerErrors, onOnboard,
  onCancelInstall, onAuthenticate, onOpenGuidance, onCloseGuidance,
  onToggleAdding, onRun, onOpenCapabilities,
}: AgentManagementContentProps) {
  const metrics = agentMetrics(snapshot);
  const boundIds = new Set(snapshot.bindings.map((item) => item.agentInstanceId));
  return <section className="agents-view">
    <ManagementHero
      title="Agent 管理"
      description="管理真实的本地连接并验证可用性；每种能力使用哪个实例，请前往 能力管理配置。"
      summary={metrics.map((metric) => <PageMetric key={metric.label} {...metric} />)}
    />

    <div className="agent-provider-sections">
      {providerSections.map((section) => {
        const instances = snapshot.instances.filter((instance) => instance.providerKind === section.kind);
        const isAdding = addingProvider === section.kind;
        const install = installGuidanceFor(guidance, section.kind);
        const hasDetectedInstance = instances.some((instance) => Boolean(instance.discoveredVersion));
        const canInstall = install?.automaticInstall ?? install?.supported;
        const task = tasks?.[section.kind];
        const error = providerErrors?.[section.kind];
        const missing = !hasDetectedInstance && !task;
        return <section className="agent-provider-section" key={section.kind}>
          <div className="agent-provider-heading">
            <div><h2>{providerLabel(section.kind)}</h2><p>{section.description}</p></div>
            <div className="agent-provider-heading-actions">
              {canInstall && missing && <button
                type="button"
                className="secondary-action agent-install-action"
                onClick={() => void onOnboard(section.kind, true, false)}
              ><Download size={16} />{error?.install ? "重试安装" : "一键安装"}</button>}
              {install && missing && <button type="button" className="secondary-action" onClick={() => onOpenGuidance(section.kind)}>安装指引</button>}
              <button type="button" className="secondary-action" disabled={Boolean(task)} onClick={() => void onOnboard(section.kind, false, true)}><RefreshCw size={15} />重新检测</button>
              <button type="button" className="secondary-action" onClick={() => onToggleAdding(section.kind)}><Plus size={16} />{isAdding ? "收起" : section.addLabel}</button>
            </div>
          </div>
          {task && (
            <div className="agent-provider-progress">
              <p role="status"><LoaderCircle size={15} className="spin" aria-hidden="true" />{taskLabels[task.stage]}</p>
              {task.install && task.stage !== "verifying" && <button type="button" className="secondary-action" onClick={() => onCancelInstall(section.kind)}>取消安装</button>}
            </div>
          )}
          {error && <p className="inline-agent-error agent-provider-message" role="alert"><CircleAlert size={15} aria-hidden="true" />{error.message}</p>}
          {missing && install && !canInstall && <p className="agent-provider-message">{install.unsupportedReason ?? "当前平台未提供一键安装。"}</p>}
          <div className="agent-grid">
            {activeGuide === section.kind && install && <AgentInstallGuide
              guidance={install}
              onClose={onCloseGuidance}
              onRecheck={async () => {
                if (!await onOnboard(section.kind, false, true)) throw new Error("Agent 检查未通过");
              }}
            />}
            {instances.map((instance) => <AgentCard
              key={instance.id}
              instance={instance}
              bound={boundIds.has(instance.id)}
              busy={Boolean(task)}
              onAuthenticate={(credential) => onAuthenticate(section.kind, instance.id, credential)}
              onInstallGuide={instance.connectionState === "failed" && !instance.discoveredVersion ? () => onOpenGuidance(section.kind) : undefined}
              onSave={(input) => onRun(section.kind, input.enabled ? "verifying" : "saving", async () => {
                const saved = await api.saveAgentInstance(input);
                return input.enabled ? api.verifyAgentInstance(input.id) : saved;
              })}
              onDiscover={() => onRun(section.kind, "detecting", () => api.discoverAgentInstance(instance.id))}
              onVerify={() => onRun(section.kind, "verifying", () => api.verifyAgentInstance(instance.id))}
              onDelete={async () => {
                if (await confirm(`删除 ${instance.displayName}？`, { title: "删除 Agent 实例", kind: "warning" })) {
                  await onRun(section.kind, "saving", () => api.deleteAgentInstance(instance.id));
                }
              }}
            />)}
            {instances.length === 0 && !isAdding && !task && <div className="agent-provider-empty">未发现本地安装</div>}
            {isAdding && <NewAgentCard
              provider={section.kind}
              busy={Boolean(task)}
              onCancel={() => onToggleAdding(section.kind)}
              onSave={async (input) => {
                if (await onRun(section.kind, "verifying", async () => {
                  await api.saveAgentInstance(input);
                  return api.verifyAgentInstance(input.id);
                })) onToggleAdding(section.kind);
              }}
            />}
          </div>
        </section>;
      })}
    </div>

    <div className="agent-grid agent-unsupported-grid">
      {snapshot.adapters.filter((adapter) => !adapter.supported).map((adapter) => <article className="agent-card unsupported" key={adapter.kind}><div className="agent-card-top"><span className="agent-logo"><Unplug size={19} /></span><div><h3>{adapter.displayName}</h3><span>Provider Adapter</span></div><span className="status-chip unsupported">尚未支持</span></div><p>Adapter 类型已保留，但当前版本不会创建连接、执行探测或承载能力。</p></article>)}
    </div>

    <div className="agent-routing-handoff"><div><h2>下一步：配置能力路由</h2><p>为 Designer、Coder、Tester、Reviewer 分别选择执行 Agent。</p></div><button className="secondary-action" onClick={onOpenCapabilities}>打开 能力管理</button></div>
  </section>;
}

const taskLabels: Record<ProviderTask["stage"], string> = {
  detecting: "正在检测本地安装…",
  installing: "正在安装…",
  verifying: "正在验证 Agent 连接…",
  saving: "正在更新实例…",
  authenticating: "正在认证并验证连接…",
};

type AgentCardProps = {
  instance: AgentInstance;
  bound: boolean;
  busy: boolean;
  onInstallGuide?: () => void;
  onAuthenticate: (credential?: string) => Promise<boolean>;
  onSave: (input: AgentInstanceInput) => Promise<unknown>;
  onDiscover: () => Promise<unknown>;
  onVerify: () => Promise<unknown>;
  onDelete: () => Promise<void>;
};

function AgentCard({ instance, bound, busy, onInstallGuide, onAuthenticate, onSave, onDiscover, onVerify, onDelete }: AgentCardProps) {
  const isDsh = instance.providerKind === "deepseek_harness";
  const isQoder = instance.providerKind === "qoder";
  const [name, setName] = useState(instance.displayName);
  const [path, setPath] = useState(instance.executablePath ?? "");
  const [providerRoute, setProviderRoute] = useState(instance.providerRoute ?? "");
  const [model, setModel] = useState(instance.model ?? "");
  const [agentName, setAgentName] = useState(instance.agentName ?? "");
  const savedProviderConfig = JSON.stringify(instance.providerConfig, null, 2);
  const [providerConfig, setProviderConfig] = useState(savedProviderConfig);
  const [enabled, setEnabled] = useState(instance.enabled);
  const [authOpen, setAuthOpen] = useState(false);
  useEffect(() => { setName(instance.displayName); }, [instance.displayName]);
  useEffect(() => { setPath(instance.executablePath ?? ""); }, [instance.executablePath]);
  useEffect(() => { setProviderRoute(instance.providerRoute ?? ""); }, [instance.providerRoute]);
  useEffect(() => { setModel(instance.model ?? ""); }, [instance.model]);
  useEffect(() => { setAgentName(instance.agentName ?? ""); }, [instance.agentName]);
  useEffect(() => { setProviderConfig(savedProviderConfig); }, [savedProviderConfig]);
  useEffect(() => { setEnabled(instance.enabled); }, [instance.enabled]);
  const parsedConfig = parseObject(providerConfig);
  const dirty = useMemo(() => name !== instance.displayName || path !== (instance.executablePath ?? "") || providerRoute !== (instance.providerRoute ?? "") || model !== (instance.model ?? "") || agentName !== (instance.agentName ?? "") || providerConfig !== JSON.stringify(instance.providerConfig, null, 2) || enabled !== instance.enabled, [agentName, enabled, instance, model, name, path, providerConfig, providerRoute]);
  const complete = agentInputIsComplete({ providerKind: instance.providerKind, providerRoute, model });
  const authRequired = instance.lastError?.startsWith("需要认证");
  const canAuthenticate = instance.enabled && Boolean(instance.discoveredVersion) && !instance.lastError?.includes("系统沙箱");
  const status = !instance.enabled ? "已禁用"
    : authRequired ? "需要认证"
    : instance.connectionState === "unverified" ? instance.discoveredVersion ? "已安装 · 待验证" : "未检测"
    : instance.connectionState === "ready" ? "可用" : "验证失败";
  const Icon = instance.connectionState === "ready" ? CheckCircle2 : instance.connectionState === "failed" ? CircleAlert : Wifi;
  return <article className="agent-card supported">
    <div className="agent-card-top"><span className="agent-logo"><Bot size={19} /></span><div><h3>{instance.displayName}</h3><span>{instance.id} · {providerLabel(instance.providerKind)}</span></div><span className={`status-chip ${instance.connectionState}`}><Icon size={13} />{status}</span></div>
    <div className="agent-fields">
      <label>实例名称<input value={name} onChange={(event) => setName(event.target.value)} /></label>
      <label>{isDsh ? "Python 路径" : isQoder ? "Qoder CLI 路径" : "Codex CLI 路径"}<input value={path} onChange={(event) => setPath(event.target.value)} placeholder={isDsh ? "留空则从 PATH 发现 python3" : "留空则从 PATH 自动发现"} /></label>
      {isDsh && <label>Provider route<input value={providerRoute} onChange={(event) => setProviderRoute(event.target.value)} placeholder="例如 deepseek-official" /></label>}
      <label>{isDsh ? "Model" : "模型覆盖"}<input value={model} onChange={(event) => setModel(event.target.value)} placeholder={isDsh ? "例如 deepseek-v4-flash" : "留空则使用 Agent 默认模型"} /></label>
      {isQoder && <label>Qoder Agent<input value={agentName} onChange={(event) => setAgentName(event.target.value)} placeholder="可选，例如 archmage-coder" /></label>}
      {isQoder && <label>显式扩展配置<textarea value={providerConfig} onChange={(event) => setProviderConfig(event.target.value)} rows={6} />{!parsedConfig && <span className="inline-agent-error">必须是一个 JSON 对象</span>}</label>}
      {isQoder && <p className="agent-provider-note">默认复用 Qoder CLI 的登录状态。需要切换凭据时可在认证中配置个人访问令牌。</p>}
      {isDsh && <p className="agent-provider-note">认证默认使用本机 DSH 凭据，可在认证中为此实例保存 DeepSeek API Key。</p>}
      <label className="agent-enabled"><input type="checkbox" checked={enabled} disabled={bound} onChange={(event) => setEnabled(event.target.checked)} />启用实例{bound && <span>（已绑定能力）</span>}</label>
    </div>
    <div className="agent-facts">
      <span>版本<strong>{instance.discoveredVersion ?? "尚未读取"}</strong></span>
      <span>上次验证<strong>{instance.lastVerifiedAt ? new Date(instance.lastVerifiedAt).toLocaleString() : "从未"}</strong></span>
      {instance.installationSource && <span>来源<strong>{instance.installationSource === "archmage" ? "Archmage 安装" : "本机安装"}</strong></span>}
      {instance.detectedPath && <span>实际路径<strong>{instance.detectedPath}</strong></span>}
    </div>
    {authRequired ? <p className="inline-agent-error"><CircleAlert size={14} aria-hidden="true" />请登录或更新此实例的凭据。</p>
      : instance.lastError && <p className="inline-agent-error"><CircleAlert size={14} aria-hidden="true" />{instance.lastError}</p>}
    <div className="agent-actions">
      {onInstallGuide && <button type="button" disabled={busy} onClick={onInstallGuide}>查看安装指引</button>}
      {canAuthenticate && <button type="button" disabled={busy || dirty} aria-expanded={authOpen} onClick={() => setAuthOpen(!authOpen)}>
        <KeyRound size={15} />{authOpen ? "收起认证" : "配置认证"}
      </button>}
      <button disabled={!dirty || busy || !name.trim() || !complete || (isQoder && !parsedConfig)} onClick={() => onSave({
        id: instance.id, providerKind: instance.providerKind, displayName: name.trim(), executablePath: path.trim() || null,
        providerRoute: isDsh ? providerRoute.trim() || null : null, model: model.trim() || null,
        agentName: isQoder ? agentName.trim() || null : null, providerConfig: isQoder ? parsedConfig! : {}, enabled,
      })}><Save size={15} />保存配置</button>
      <button disabled={busy || dirty || !enabled} onClick={onDiscover}>{isDsh ? "检查 SDK" : "检查 CLI"}</button>
      <button className="verify" disabled={busy || dirty || !enabled} onClick={onVerify}><Wifi size={15} />重新验证</button>
      {!bound && <button disabled={busy} onClick={onDelete}>删除</button>}
    </div>
    {authOpen && canAuthenticate && <AgentAuthentication
      instance={instance}
      busy={busy || dirty}
      onAuthenticate={onAuthenticate}
      onClose={() => setAuthOpen(false)}
    />}
  </article>;
}

function AgentAuthentication({ instance, busy, onAuthenticate, onClose }: {
  instance: AgentInstance;
  busy: boolean;
  onAuthenticate: (credential?: string) => Promise<boolean>;
  onClose: () => void;
}) {
  const [credential, setCredential] = useState("");
  const isCodex = instance.providerKind === "codex";
  const isQoder = instance.providerKind === "qoder";
  const credentialLabel = isCodex ? "OpenAI API Key" : isQoder ? "Qoder Personal Access Token" : "DeepSeek API Key";

  async function submit(value?: string) {
    if (value) setCredential("");
    await onAuthenticate(value);
  }

  return <form className="agent-authentication" onSubmit={(event) => {
    event.preventDefault();
    if (credential.trim()) void submit(credential.trim());
  }}>
    <div className="agent-fields">
      <label>{credentialLabel}
        <input
          type="password"
          autoComplete="off"
          spellCheck={false}
          value={credential}
          disabled={busy}
          onChange={(event) => setCredential(event.target.value)}
          placeholder={instance.hasSavedCredential ? "已保存，可输入新凭据" : "输入凭据"}
        />
      </label>
      <p className="agent-provider-note">
        {instance.hasSavedCredential
          ? "已在系统凭据库中保存此实例的凭据。"
          : "凭据保存在系统凭据库，保存后自动验证连接。"}
      </p>
    </div>
    <div className="agent-actions">
      {(isCodex || isQoder) && <button type="button" disabled={busy} onClick={() => void submit()}>
        <ExternalLink size={15} />{isCodex ? "使用 ChatGPT 登录" : "使用 Qoder 登录"}
      </button>}
      <button type="button" onClick={onClose}>关闭</button>
      <button type="submit" className="verify" disabled={busy || !credential.trim()}>保存并验证</button>
    </div>
  </form>;
}

function AgentInstallGuide({ guidance, onClose, onRecheck }: { guidance: AgentInstallGuidance; onClose: () => void; onRecheck: () => Promise<void> }) {
  const [feedback, setFeedback] = useState<string | null>(null);
  const [checking, setChecking] = useState(false);
  const platform = guidance.platform === "macos" ? "macOS" : guidance.platform === "windows" ? "Windows" : guidance.platform;

  async function copyCommand() {
    if (!guidance.command) return;
    try {
      await navigator.clipboard.writeText(guidance.command);
      setFeedback("安装命令已复制");
    } catch (reason) {
      setFeedback(`复制失败：${String(reason)}`);
    }
  }

  async function openDocumentation() {
    try {
      await openUrl(guidance.documentationUrl);
      setFeedback("已打开官方文档");
    } catch (reason) {
      setFeedback(`无法打开官方文档：${String(reason)}`);
    }
  }

  async function recheck() {
    setChecking(true);
    try {
      await onRecheck();
      setFeedback("检查完成。");
    } catch (reason) {
      setFeedback(`检查失败：${String(reason)}`);
    } finally {
      setChecking(false);
    }
  }

  return <article className={`agent-install-guide ${guidance.supported ? "supported" : "unsupported"}`}>
    <div className="agent-install-guide-heading"><div><span>{platform} · {guidance.architecture}</span><h3>{providerLabel(guidance.providerKind)} 安装指引</h3></div><button type="button" className="agent-guide-close" aria-label="关闭安装指引" onClick={onClose}><X size={17} /></button></div>
    {guidance.supported ? <>
      <p>也可以在系统终端中执行以下官方命令，完成后重新检查。</p>
      {guidance.prerequisite && <p className="agent-install-prerequisite"><strong>前置条件</strong>{guidance.prerequisite}</p>}
      {guidance.command && <pre><code>{guidance.command}</code></pre>}
    </> : <p className="agent-install-unsupported"><CircleAlert size={16} />{guidance.unsupportedReason}</p>}
    <div className="agent-install-guide-actions">
      {guidance.command && <button type="button" onClick={copyCommand}>{feedback === "安装命令已复制" ? <Check size={15} /> : <Clipboard size={15} />}复制命令</button>}
      <button type="button" onClick={openDocumentation}><ExternalLink size={15} />打开官方文档</button>
      {guidance.supported && <button type="button" className="verify" disabled={checking} onClick={recheck}>{checking ? <LoaderCircle className="spin" size={15} /> : <RefreshCw size={15} />}重新检查</button>}
    </div>
    {feedback && <p className="agent-install-feedback" aria-live="polite">{feedback}</p>}
  </article>;
}

function NewAgentCard({ provider, busy, onCancel, onSave }: { provider: SupportedProvider; busy: boolean; onCancel: () => void; onSave: (input: AgentInstanceInput) => Promise<void> }) {
  const [id, setId] = useState("");
  const [name, setName] = useState("");
  const [path, setPath] = useState("");
  const [providerRoute, setProviderRoute] = useState("");
  const [model, setModel] = useState("");
  const [agentName, setAgentName] = useState("");
  const [providerConfig, setProviderConfig] = useState('{\n  "mcpServers": []\n}');
  const isDsh = provider === "deepseek_harness";
  const isQoder = provider === "qoder";
  const parsedConfig = parseObject(providerConfig);
  const complete = agentInputIsComplete({ providerKind: provider, providerRoute: isDsh ? providerRoute : null, model: model || null });
  return <article className="agent-card supported new-agent"><div className="agent-card-top"><span className="agent-logo"><Plus size={19} /></span><div><h3>添加 {providerLabel(provider)} 实例</h3><span>本地 Provider</span></div></div><div className="agent-fields"><label>实例 ID<input value={id} onChange={(event) => setId(event.target.value)} placeholder={provider === "codex" ? "例如 codex-work" : isQoder ? "例如 qoder-work" : "例如 dsh-work"} /></label><label>实例名称<input value={name} onChange={(event) => setName(event.target.value)} placeholder={providerLabel(provider)} /></label><label>{isDsh ? "Python 路径" : isQoder ? "Qoder CLI 路径" : "Codex CLI 路径"}<input value={path} onChange={(event) => setPath(event.target.value)} placeholder={isDsh ? "留空则从 PATH 发现 python3" : "留空则从 PATH 自动发现"} /></label>{isDsh && <label>Provider route<input value={providerRoute} onChange={(event) => setProviderRoute(event.target.value)} placeholder="例如 deepseek-official" /></label>}<label>{isDsh ? "Model" : "模型覆盖"}<input value={model} onChange={(event) => setModel(event.target.value)} placeholder={isDsh ? "例如 deepseek-v4-flash" : "留空则使用 Provider 默认模型"} /></label>{isQoder && <label>Qoder Agent<input value={agentName} onChange={(event) => setAgentName(event.target.value)} placeholder="可选，例如 archmage-coder" /></label>}{isQoder && <label>显式扩展配置<textarea value={providerConfig} onChange={(event) => setProviderConfig(event.target.value)} rows={6} />{!parsedConfig && <span className="inline-agent-error">必须是一个 JSON 对象</span>}</label>}{isDsh && <p className="agent-provider-note">创建后可验证本机凭据，也可在认证中填写 DeepSeek API Key。</p>}{isQoder && <p className="agent-provider-note">创建后可复用 Qoder CLI 登录，或为此实例配置个人访问令牌。</p>}</div><div className="agent-actions"><button onClick={onCancel}>取消</button><button className="verify" disabled={busy || !id.trim() || !name.trim() || !complete || (isQoder && !parsedConfig)} onClick={() => onSave({ id: id.trim(), providerKind: provider, displayName: name.trim(), executablePath: path.trim() || null, providerRoute: isDsh ? providerRoute.trim() || null : null, model: model.trim() || null, agentName: isQoder ? agentName.trim() || null : null, providerConfig: isQoder ? parsedConfig! : {}, enabled: true })}>{busy ? <LoaderCircle className="spin" size={15} /> : <Plus size={15} />}创建实例</button></div></article>;
}

function parseObject(text: string): Record<string, unknown> | null {
  try {
    const value: unknown = JSON.parse(text);
    return value !== null && typeof value === "object" && !Array.isArray(value)
      ? value as Record<string, unknown>
      : null;
  } catch {
    return null;
  }
}
