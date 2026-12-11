import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { AttemptResult, ChatFolder, ChatSummary, ChatTurnRequest, ChatTurnResponse, Project } from "./chatModel";
import type {
  AgentInstanceInput,
  AgentInstallGuidance,
  AgentManagementSnapshot,
  AgentOnboardingProgress,
  ArchmageLlmInput,
  ArchmageLlmView,
  CapabilityConfiguration,
  CapabilityConfigurationInput,
  CapabilityManagementSnapshot,
  CreateCapabilityInput,
  NodeSnapshot,
  RunEvent,
  RunRequest,
  RunSnapshot,
  RunSummary,
  Team,
  TeamGraph,
  SupportedAgentProvider,
} from "./model";

export const api = {
  doctor: (online = false) => invoke<Record<string, unknown>>("doctor", { online }),
  listAgentInstallGuidance: () =>
    invoke<AgentInstallGuidance[]>("list_agent_install_guidance"),
  onboardAgent: (providerKind: SupportedAgentProvider, install: boolean, force: boolean) =>
    invoke<AgentManagementSnapshot>("onboard_agent", { providerKind, install, force }),
  cancelAgentOnboarding: (providerKind: SupportedAgentProvider) =>
    invoke<void>("cancel_agent_onboarding", { providerKind }),
  authenticateAgent: (agentInstanceId: string, credential?: string) =>
    invoke<AgentManagementSnapshot>("authenticate_agent", { agentInstanceId, credential }),
  listenAgentOnboardingProgress: (callback: (progress: AgentOnboardingProgress) => void) =>
    listen<AgentOnboardingProgress>("agent-onboarding-progress", ({ payload }) => callback(payload)),
  getAgentManagement: () =>
    invoke<AgentManagementSnapshot>("get_agent_management"),
  saveAgentInstance: (input: AgentInstanceInput) =>
    invoke<AgentManagementSnapshot>("save_agent_instance", { input }),
  discoverAgentInstance: (agentInstanceId: string) =>
    invoke<AgentManagementSnapshot>("discover_agent_instance", { agentInstanceId }),
  verifyAgentInstance: (agentInstanceId: string) =>
    invoke<AgentManagementSnapshot>("verify_agent_instance", { agentInstanceId }),
  deleteAgentInstance: (agentInstanceId: string) =>
    invoke<AgentManagementSnapshot>("delete_agent_instance", { agentInstanceId }),
  bindCapability: (capability: NodeSnapshot["key"], agentInstanceId: string) =>
    invoke<AgentManagementSnapshot>("bind_capability", { capability, agentInstanceId }),
  getCapabilityManagement: () =>
    invoke<CapabilityManagementSnapshot>("get_capability_management"),
  createCapability: (input: CreateCapabilityInput) =>
    invoke<CapabilityConfiguration>("create_capability", { input }),
  saveCapabilityConfiguration: ({ workspaceAccess, ...input }: CapabilityConfigurationInput) =>
    invoke<CapabilityManagementSnapshot>("save_capability_configuration", { input, workspaceAccess }),
  archmageLlmGet: () => invoke<ArchmageLlmView | null>("archmage_llm_get"),
  archmageLlmSave: (input: ArchmageLlmInput) => invoke<ArchmageLlmView>("archmage_llm_save", { input }),
  archmageLlmTest: (input: ArchmageLlmInput) => invoke<void>("archmage_llm_test", { input }),
  listTeams: () => invoke<Team[]>("list_teams"),
  createTeam: (name: string, graph: TeamGraph) => invoke<Team>("create_team", { name, graph }),
  saveTeam: (id: string, revision: number, name: string, graph: TeamGraph) =>
    invoke<Team>("save_team", { id, revision, name, graph }),
  listRuns: () => invoke<RunSummary[]>("list_runs"),
  deleteChat: (chatId: string) => invoke<void>("delete_chat", { chatId }),
  listChats: () => invoke<ChatSummary[]>("list_chats"),
  listProjects: () => invoke<Project[]>("list_projects"),
  createProject: (name: string, folder: string) => invoke<Project>("create_project", { name, folder }),
  assignChatProject: (chatId: string, projectId: string) => invoke<void>("assign_chat_project", { chatId, projectId }),
  inspectChatFolder: (folder: string) => invoke<ChatFolder>("inspect_chat_folder", { folder }),
  submitChatTurn: (request: ChatTurnRequest) => invoke<ChatTurnResponse>("submit_chat_turn", { request }),
  attemptResults: (runId: string) => invoke<AttemptResult[]>("list_run_attempt_results", { runId }),
  activeRunIds: () => invoke<string[]>("active_run_ids"),
  snapshot: (runId: string) => invoke<RunSnapshot>("get_run_snapshot", { runId }),
  events: (runId: string, afterSequence = 0) =>
    invoke<RunEvent[]>("list_events", { runId, afterSequence }),
  startRun: (request: RunRequest) => invoke<string>("start_run", { request }),
  cancelRun: (runId: string) => invoke<void>("cancel_run", { runId }),
  revealWorkspace: (runId: string) => invoke<void>("reveal_workspace", { runId }),
  onRunEvent: (handler: (runId: string) => void): Promise<UnlistenFn> =>
    listen<{ runId: string; eventSequence: number }>("run-event", (event) =>
      handler(event.payload.runId),
    ),
};
