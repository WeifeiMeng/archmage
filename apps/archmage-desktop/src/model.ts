import type { CapabilityIconId } from "./CapabilityIcon";

export type RunRequest = { repository: string; goal: string; teamId?: string; targetBranch?: string };
export type ProviderKind = "codex" | "deepseek_harness" | "qoder" | "claude" | "openclaw" | "hermes";
export type ConnectionState = "unverified" | "ready" | "failed";
export const BUILT_IN_CAPABILITIES = ["designer", "coder", "tester", "reviewer"] as const;
export type BuiltInCapabilityKey = typeof BUILT_IN_CAPABILITIES[number];
export type CustomCapabilityKey = `custom-${string}`;
export type CapabilityKey = BuiltInCapabilityKey | CustomCapabilityKey;
export type CapabilityWorkspaceAccess = "read_only" | "workspace_write";

export function isBuiltInCapability(key: CapabilityKey): key is BuiltInCapabilityKey {
  return BUILT_IN_CAPABILITIES.some((builtIn) => builtIn === key);
}

export type TeamNode = { capability: CapabilityKey; x: number; y: number };
export type TeamEdge = { from: CapabilityKey; to: CapabilityKey };
export type TeamGraph = { nodes: TeamNode[]; edges: TeamEdge[]; mode?: "legacy" | "flow" | "routed"; entry?: CapabilityKey | null; terminal?: CapabilityKey | null };
export type Team = { id: string; name: string; revision: number; graph: TeamGraph };
export type ArchmageLlmView = { endpoint: string; model: string; hasApiKey: boolean; verifiedAt?: number | null };
export type ArchmageLlmInput = { endpoint: string; model: string; apiKey?: string };

export type TeamLoadState = "loading" | "ready" | "failed";
export type AppView = "runs" | "agents" | "capabilities" | "teams" | "settings" | "archmage-llm";

export type SupportedAgentProvider = Extract<ProviderKind, "codex" | "deepseek_harness" | "qoder">;
export type AgentOnboardingProgress = {
  providerKind: SupportedAgentProvider;
  stage: "detecting" | "installing" | "verifying";
};

export type AgentInstallGuidance = {
  providerKind: ProviderKind;
  platform: string;
  architecture: string;
  supported: boolean;
  automaticInstall?: boolean;
  detected: boolean;
  prerequisite: string | null;
  command: string | null;
  documentationUrl: string;
  unsupportedReason: string | null;
};

export function installGuidanceFor(guidance: AgentInstallGuidance[], provider: ProviderKind): AgentInstallGuidance | undefined {
  return guidance.find((item) => item.providerKind === provider);
}

export function selectedTeamForRun(teams: Team[], teamId: string, loadState: TeamLoadState): Team | null {
  return loadState === "ready" ? teams.find((team) => team.id === teamId) ?? null : null;
}

export function shouldConfirmCapabilityExit(current: AppView, next: AppView, dirty: boolean): boolean {
  return current === "capabilities" && next !== "capabilities" && dirty;
}

export type AdapterDescriptor = {
  kind: ProviderKind;
  displayName: string;
  supported: boolean;
};

export type AgentInstance = {
  id: string;
  providerKind: ProviderKind;
  displayName: string;
  executablePath: string | null;
  providerRoute: string | null;
  model: string | null;
  agentName: string | null;
  providerConfig: Record<string, unknown>;
  enabled: boolean;
  connectionState: ConnectionState;
  discoveredVersion: string | null;
  lastVerifiedAt: string | null;
  lastError: string | null;
  verificationThreadId: string | null;
  hasSavedCredential?: boolean;
  detectedPath?: string | null;
  installationSource?: "local" | "archmage" | null;
};

export type AgentInstanceInput = Pick<
  AgentInstance,
  "id" | "providerKind" | "displayName" | "executablePath" | "model" | "agentName" | "providerConfig" | "enabled"
> & { providerRoute: string | null };

export type CapabilityBinding = {
  capability: CapabilityKey;
  agentInstanceId: string;
};

export type CapabilityGuidance = { name: string; purpose: string };

export type CapabilityConfiguration = {
  key: CapabilityKey;
  displayName: string;
  icon?: CapabilityIconId;
  description: string;
  extraInstructions: string;
  skills: CapabilityGuidance[];
  tools: CapabilityGuidance[];
  agentInstanceId: string;
  revision: number;
  promptVersion: string;
  workspaceAccess?: CapabilityWorkspaceAccess;
};

export type CapabilityConfigurationInput = Omit<CapabilityConfiguration, "promptVersion">;
export type CreateCapabilityInput = Pick<CapabilityConfiguration, "displayName" | "description" | "icon" | "agentInstanceId"> & {
  workspaceAccess: CapabilityWorkspaceAccess;
};

export function capabilityDraft(current: CapabilityConfiguration): CapabilityConfigurationInput {
  const { promptVersion: _promptVersion, ...input } = current;
  return { ...input, icon: current.icon ?? "default", skills: current.skills.map((item) => ({ ...item })), tools: current.tools.map((item) => ({ ...item })) };
}

export function isCapabilityDirty(current: CapabilityConfiguration, draft: CapabilityConfigurationInput): boolean {
  return JSON.stringify(capabilityDraft(current)) !== JSON.stringify(draft);
}

export function capabilityDisplayName(configuration: Pick<CapabilityConfiguration, "displayName"> | undefined, key: CapabilityKey): string {
  return configuration?.displayName || key[0].toUpperCase() + key.slice(1);
}

export function teamModeLabel(mode: TeamGraph["mode"]): string {
  if (mode === "routed") return "动态路由";
  if (mode === "flow") return "消息流";
  return "历史咨询";
}

export function teamRunOverview(team: Team) {
  const name = (key: CapabilityKey) => capabilityDisplayName(undefined, key);
  const graph = team.graph;
  return {
    members: graph.nodes.map((node) => name(node.capability)),
    routes: graph.edges.map((edge) => `${name(edge.from)} → ${name(edge.to)}`),
    detail: graph.mode === "flow"
      ? `入口 ${name(graph.entry!)} · 可完成 ${name(graph.terminal!)}`
      : graph.mode === "routed" ? "Archmage 根据任务和交付选择成员。" : "历史咨询模式",
  };
}

export type TopologyEdge = {
  from: CapabilityKey;
  to: CapabilityKey;
  kind: "execution" | "context";
};

export function groupTopologyEdges(edges: TopologyEdge[]) {
  return {
    execution: edges.filter((edge) => edge.kind === "execution"),
    context: edges.filter((edge) => edge.kind === "context"),
  };
}

export type CapabilityManagementSnapshot = {
  configurations: CapabilityConfiguration[];
  instances: AgentInstance[];
  edges: TopologyEdge[];
};

export type AgentManagementSnapshot = {
  adapters: AdapterDescriptor[];
  instances: AgentInstance[];
  bindings: CapabilityBinding[];
};

export type FrozenAgentBinding = {
  agentInstanceId: string;
  displayName: string;
  providerKind: ProviderKind;
  executablePath: string | null;
  providerRoute: string | null;
  model: string | null;
  discoveredVersion: string | null;
  agentName: string | null;
  providerConfig: Record<string, unknown>;
};

export type NodeSnapshot = {
  id: string;
  key: CapabilityKey;
  state: string;
  revision: number;
  result: {
    attemptId: string;
    threadId: string;
    resultArtifactId: string;
    changesetArtifactId: string | null;
    output: Record<string, unknown>;
  } | null;
};

export type FixedDeliveryRouting = { decision: string; next: CapabilityKey[] };
export type FlowDeliveryRouting = FixedDeliveryRouting | {
  action: "dispatch";
  capability_id: CapabilityKey;
  artifact_ids: string[];
  reason: string;
};

export type FlowDelivery = {
  id: string; runId: string; sequence: number;
  sourceAttemptId: string | null; target: CapabilityKey;
  payloadArtifactId: string | null; state: string;
  attemptId: string | null; routing: FlowDeliveryRouting | null;
  output?: Record<string, unknown> | null;
};

export type RunSnapshot = {
  id: string;
  goal: string;
  repository: string;
  checks: { checkId: string; command: string }[];
  agentBindings: Record<NodeSnapshot["key"], FrozenAgentBinding>;
  capabilityConfigurations: Record<CapabilityKey, CapabilityConfiguration>;
  team: Team | null;
  state: string;
  outcome: string | null;
  revision: number;
  createdAt: string;
  lastEventSequence: number;
  nodes: NodeSnapshot[];
  consultations: {
    id: string;
    runId: string;
    sourceNodeId: string;
    sourceAttemptId: string;
    targetCapability: CapabilityKey;
    round: number;
    decision: "approved" | "changes_requested";
    summary: string;
    suggestions: string[];
    result: Record<string, unknown>;
    resultSha256: string;
    threadId: string;
  }[];
  consultationProcesses: { sourceNodeId: string; sourceAttemptId: string; targetCapability: CapabilityKey }[];
  flowDeliveries?: FlowDelivery[];
  flowStepLimit?: number;
  workspace: string | null;
};

export type RunSummary = Pick<
  RunSnapshot,
  "id" | "goal" | "state" | "createdAt" | "lastEventSequence"
>;

export type RunEvent = {
  run_id: string;
  sequence: number;
  event_type: string;
  node_id: string | null;
  attempt_id: string | null;
  schema_version: number;
  payload: Record<string, unknown>;
  created_at: string;
};

export type TimelineState = {
  events: RunEvent[];
  lastSequence: number;
  needsRefresh: boolean;
};

export const initialTimelineState: TimelineState = {
  events: [],
  lastSequence: 0,
  needsRefresh: false,
};

export function toRunRequest(repository: string, goal: string, teamId?: string, targetBranch?: string): RunRequest {
  const branch = targetBranch?.trim();
  return { repository: repository.trim(), goal: goal.trim(), ...(teamId ? { teamId } : {}), ...(branch ? { targetBranch: branch } : {}) };
}

export const connectionLabel = (state: ConnectionState) =>
  ({ unverified: "连接未验证", ready: "可用", failed: "连接失败" })[state];

export const isSupportedProvider = (provider: ProviderKind) =>
  provider === "codex" || provider === "deepseek_harness" || provider === "qoder";

export const providerLabel = (provider: ProviderKind) =>
  ({ codex: "Codex", deepseek_harness: "DeepSeek Harness", qoder: "Qoder", claude: "Claude", openclaw: "OpenClaw", hermes: "Hermes" })[provider];

export function agentInputIsComplete(input: Pick<AgentInstanceInput, "providerKind" | "providerRoute" | "model">): boolean {
  return input.providerKind !== "deepseek_harness"
    || Boolean(input.providerRoute?.trim() && input.model?.trim());
}

export function runBindingIssues(snapshot: AgentManagementSnapshot, capabilities: readonly CapabilityKey[] = BUILT_IN_CAPABILITIES): string[] {
  return capabilities.flatMap((capability) => {
    const binding = snapshot.bindings.find((item) => item.capability === capability);
    if (!binding) return [`${capability}: 未绑定 Agent`];
    const instance = snapshot.instances.find((item) => item.id === binding.agentInstanceId);
    if (!instance) return [`${capability}: Agent 实例不存在`];
    if (!instance.enabled) return [`${capability}: Agent 实例已禁用`];
    if (!isSupportedProvider(instance.providerKind)) return [`${capability}: Provider 尚未支持`];
    return [];
  });
}

export function reduceEvent(state: TimelineState, event: RunEvent): TimelineState {
  if (event.sequence <= state.lastSequence) return state;
  return {
    events: [...state.events, event],
    lastSequence: event.sequence,
    needsRefresh: state.lastSequence > 0 && event.sequence !== state.lastSequence + 1,
  };
}

export const isActive = (state?: string) =>
  state === "created" || state === "provisioning" || state === "running";
