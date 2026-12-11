import { ArrowDown, ArrowLeft, ArrowUp, ChevronRight, Folder, FolderPlus, GitBranch, History, LoaderCircle, MessageSquare, PanelLeft, Plus, Settings, SlidersHorizontal, Trash2 } from "lucide-react";
import { isTauri } from "@tauri-apps/api/core";
import { confirm, open } from "@tauri-apps/plugin-dialog";
import { useCallback, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { api } from "./api";
import { ChatTurnMessage, ChatUserMessage } from "./ChatTranscript";
import { ProjectCreateDialog } from "./ProjectCreateDialog";
import { folderDisplayName, runStateLabel, type ChatFolder, type ChatSummary, type ChatTurnRequest, type Project, type RunTarget } from "./chatModel";
import { isActive, runBindingIssues, type AgentManagementSnapshot, type RunSummary, type Team } from "./model";
import "./chat.css";

type Draft = { goal: string; folder?: ChatFolder; teamId?: string; targetBranch: string };
type PendingTurn = {
  requestId: string;
  goal: string;
  teamId: string;
  teamName: string;
  folder: ChatFolder;
  projectId?: string | null;
} & (
  | { state: "sending" | "confirming" }
  | { state: "accepted"; runId: string }
  | { state: "failed"; reason: string }
);
type ChatHomeProps = {
  active: boolean;
  detail?: ReactNode;
  detailRunId?: string;
  onSettings: () => void;
  onManageTeams: () => void;
  onManageCapabilities: () => void;
  onOpenRun: (target: RunTarget) => void;
  onReturnToChat: () => void;
};

const emptyDraft: Draft = { goal: "", targetBranch: "" };
const temporaryDraft = "";
const projectDraftPrefix = "project:";
const projectDraftKey = (id: string) => `${projectDraftPrefix}${id}`;
const folderMode = (kind: ChatFolder["workspaceKind"]) =>
  kind === "git_worktree" ? "隔离工作区" : "直接在所选文件夹中执行";
const submissionLabels = { sending: "正在发送", confirming: "等待确认", accepted: "已发送", failed: "发送失败" };

function hasPersistedTurn(chat: ChatSummary | undefined, pending: PendingTurn) {
  return chat?.turns.some((turn) =>
    turn.requestId === pending.requestId || (pending.state === "accepted" && turn.runId === pending.runId),
  ) ?? false;
}

export function ChatHome({
  active, detail, detailRunId, onSettings, onManageTeams, onManageCapabilities, onOpenRun, onReturnToChat,
}: ChatHomeProps) {
  const desktop = isTauri();
  const [history, setHistory] = useState<{ chats: ChatSummary[]; runs: RunSummary[] }>({ chats: [], runs: [] });
  const [deletingChat, setDeletingChat] = useState<string | null>(null);
  const [deleteError, setDeleteError] = useState<string | null>(null);
  const deletionPending = useRef(false);
  const [historyError, setHistoryError] = useState<string | null>(null);
  const [projects, setProjects] = useState<Project[]>([]);
  const [projectsError, setProjectsError] = useState<string | null>(null);
  const [collapsedProjects, setCollapsedProjects] = useState<Set<string>>(new Set());
  const [sidebarOpen, setSidebarOpen] = useState(false);
  const [showProjectDialog, setShowProjectDialog] = useState(false);
  const [assigningChat, setAssigningChat] = useState<string | null>(null);
  const [setup, setSetup] = useState<{ teams: Team[]; agents: AgentManagementSnapshot } | null>(null);
  const [setupError, setSetupError] = useState<string | null>(null);
  const [setupLoading, setSetupLoading] = useState(desktop);
  const [setupRevision, setSetupRevision] = useState(0);
  const [selected, setSelected] = useState(temporaryDraft);
  const [drafts, setDrafts] = useState<Record<string, Draft>>({});
  const [errors, setErrors] = useState<Record<string, string | null>>({});
  const [submitting, setSubmitting] = useState<Set<string>>(new Set());
  const [pendingTurns, setPendingTurns] = useState<Record<string, PendingTurn>>({});
  const [selectingFolder, setSelectingFolder] = useState(false);
  const [showJump, setShowJump] = useState(false);
  const selectedRef = useRef(temporaryDraft);
  const initialSelectionHandled = useRef(false);
  const projectsGeneration = useRef(0);
  const assignmentPending = useRef(false);
  const historyGeneration = useRef(0);
  const historyRequest = useRef<Promise<void> | null>(null);
  const submissions = useRef(new Set<string>());
  const retries = useRef(new Map<string, { fingerprint: string; requestId: string }>());
  const folderDialog = useRef(false);
  const scroller = useRef<HTMLDivElement>(null);
  const transcript = useRef<HTMLDivElement>(null);
  const followTranscript = useRef(true);
  const input = useRef<HTMLTextAreaElement>(null);
  const isComposing = useRef(false);

  const chat = history.chats.find((item) => item.id === selected);
  const pending = pendingTurns[selected];
  const visiblePending = pending && !hasPersistedTurn(chat, pending) ? pending : undefined;
  const showTranscript = Boolean(chat || visiblePending);
  const isProjectDraft = selected.startsWith(projectDraftPrefix);
  const isNewChat = isProjectDraft || selected === temporaryDraft;
  const selectedProjectId = isProjectDraft ? selected.slice(projectDraftPrefix.length) : (chat?.projectId ?? pending?.projectId);
  const project = projects.find((item) => item.id === selectedProjectId);
  const matchingProject = chat && !chat.projectId ? projects.find((item) => item.folder === chat.folder) : undefined;
  const draft = drafts[selected] ?? emptyDraft;
  const lastTurn = chat?.turns.at(-1);
  const teams = setup?.teams ?? [];
  const defaultTeam = teams.find((item) => item.id === "default")?.id ?? teams[0]?.id;
  const teamChoice = draft.teamId ?? visiblePending?.teamId ?? lastTurn?.teamId ?? defaultTeam;
  const team = teams.find((item) => item.id === teamChoice);
  const folder = chat ?? (isProjectDraft ? project : draft.folder) ?? visiblePending?.folder;
  const busy = submitting.has(selected);
  const previousTurnBusy = Boolean(lastTurn && (isActive(lastTurn.state) || !lastTurn.readyForContinuation));
  const waiting = visiblePending?.state === "accepted" || previousTurnBusy;
  const bindingIssues = team && setup ? runBindingIssues(setup.agents, team.graph.nodes.map((node) => node.capability)) : [];
  const canSend = desktop && !setupLoading && !setupError && !!team && !!folder
    && !bindingIssues.length && !!draft.goal.trim() && !waiting && !busy && !selectingFolder && deletingChat !== selected;
  const hasActiveRun = history.chats.some((item) =>
    item.turns.some((turn) => isActive(turn.state) || !turn.readyForContinuation),
  ) || Object.values(pendingTurns).some((turn) => turn.state === "accepted");
  const chatRunIds = new Set(history.chats.flatMap((item) => item.turns.map((turn) => turn.runId)));
  const legacyRuns = history.runs.filter((run) => !chatRunIds.has(run.id));
  const temporaryChats = history.chats.filter((item) => !item.projectId);

  const refreshProjects = useCallback(async () => {
    const generation = ++projectsGeneration.current;
    try {
      const items = await api.listProjects();
      if (generation !== projectsGeneration.current) return;
      setProjects(items);
      setProjectsError(null);
      if (!initialSelectionHandled.current && items[0]) {
        const key = projectDraftKey(items[0].id);
        selectedRef.current = key;
        setSelected(key);
      }
      initialSelectionHandled.current = true;
    } catch (reason) {
      if (generation === projectsGeneration.current) setProjectsError(String(reason));
    }
  }, []);

  useEffect(() => {
    if (!desktop) return;
    void refreshProjects();
    return () => { projectsGeneration.current += 1; };
  }, [desktop, refreshProjects]);

  const refreshHistory = useCallback(async (force = true) => {
    const generation = historyGeneration.current;
    if (historyRequest.current && force) await historyRequest.current;
    if (generation !== historyGeneration.current) return;
    if (historyRequest.current) return historyRequest.current;
    const read = async () => {
      try {
        const [chats, runs] = await Promise.all([api.listChats(), api.listRuns()]);
        if (generation !== historyGeneration.current) return;
        setHistory({ chats, runs });
        setPendingTurns((current) => {
          const pending = Object.entries(current);
          const remaining = pending.filter(([chatId, turn]) => turn.state !== "accepted" ||
            !hasPersistedTurn(chats.find((item) => item.id === chatId), turn));
          return remaining.length === pending.length ? current : Object.fromEntries(remaining);
        });
        setHistoryError(null);
      } catch (reason) {
        if (generation === historyGeneration.current) setHistoryError(String(reason));
      } finally {
        if (generation === historyGeneration.current) historyRequest.current = null;
      }
    };
    historyRequest.current = read();
    return historyRequest.current;
  }, []);

  useEffect(() => {
    if (!desktop) return;
    let stopped = false;
    let unlisten: (() => void) | undefined;
    void refreshHistory();
    void api.onRunEvent(() => {
      if (!stopped) void refreshHistory();
    }).then((unsubscribe) => {
      if (stopped) unsubscribe();
      else unlisten = unsubscribe;
    }).catch(() => undefined);
    return () => {
      stopped = true;
      historyGeneration.current += 1;
      historyRequest.current = null;
      unlisten?.();
    };
  }, [desktop, refreshHistory]);

  useEffect(() => {
    if (!desktop || !hasActiveRun) return;
    const timer = window.setInterval(() => void refreshHistory(false), 1200);
    return () => window.clearInterval(timer);
  }, [desktop, hasActiveRun, refreshHistory]);

  useEffect(() => {
    if (!active || !desktop) return;
    let stopped = false;
    setSetupLoading(true);
    setSetupError(null);
    void Promise.all([api.listTeams(), api.getAgentManagement()]).then(([nextTeams, agents]) => {
      if (!stopped) setSetup({ teams: nextTeams, agents });
    }).catch((reason) => {
      if (!stopped) setSetupError(String(reason));
    }).finally(() => {
      if (!stopped) setSetupLoading(false);
    });
    return () => { stopped = true; };
  }, [active, desktop, setupRevision]);

  useLayoutEffect(() => {
    followTranscript.current = true;
    setShowJump(false);
    scroller.current?.scrollTo?.({ top: scroller.current.scrollHeight });
  }, [selected, Boolean(detail)]);

  useEffect(() => {
    if (!transcript.current || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(() => {
      if (followTranscript.current && scroller.current) scroller.current.scrollTop = scroller.current.scrollHeight;
    });
    observer.observe(transcript.current);
    return () => observer.disconnect();
  }, [showTranscript, Boolean(detail)]);

  function navigateChat(id: string) {
    initialSelectionHandled.current = true;
    selectedRef.current = id;
    setSelected(id);
    setSidebarOpen(false);
    onReturnToChat();
    requestAnimationFrame(() => input.current?.focus({ preventScroll: true }));
  }

  function expandProject(id: string) {
    setCollapsedProjects((current) => {
      if (!current.has(id)) return current;
      const next = new Set(current);
      next.delete(id);
      return next;
    });
  }

  function startProjectConversation(id: string) {
    expandProject(id);
    navigateChat(projectDraftKey(id));
  }

  function projectCreated(created: Project) {
    projectsGeneration.current += 1;
    setProjects((current) => [created, ...current.filter((item) => item.id !== created.id)]);
    setProjectsError(null);
    setShowProjectDialog(false);
    startProjectConversation(created.id);
  }

  async function assignProject(chatId: string, projectId: string) {
    if (assignmentPending.current) return;
    assignmentPending.current = true;
    setAssigningChat(chatId);
    setErrors((current) => ({ ...current, [chatId]: null }));
    try {
      await api.assignChatProject(chatId, projectId);
      expandProject(projectId);
      await refreshHistory();
    } catch (reason) {
      setErrors((current) => ({ ...current, [chatId]: String(reason) }));
    } finally {
      assignmentPending.current = false;
      setAssigningChat(null);
    }
  }

  function updateDraft(key: string, change: Partial<Draft>) {
    initialSelectionHandled.current = true;
    setDrafts((current) => ({ ...current, [key]: { ...(current[key] ?? emptyDraft), ...change } }));
    setErrors((current) => ({ ...current, [key]: null }));
  }

  async function chooseFolder() {
    if (folderDialog.current) return;
    const key = selected;
    initialSelectionHandled.current = true;
    folderDialog.current = true;
    setSelectingFolder(true);
    try {
      const chosen = await open({ directory: true, multiple: false, title: "选择文件夹" });
      if (typeof chosen !== "string") return;
      const nextFolder = await api.inspectChatFolder(chosen);
      updateDraft(key, { folder: nextFolder, targetBranch: "" });
    } catch (reason) {
      setErrors((current) => ({ ...current, [key]: String(reason) }));
    } finally {
      folderDialog.current = false;
      setSelectingFolder(false);
    }
  }

  async function send() {
    const key = selected;
    if (!canSend || !team || !folder || submissions.current.has(key)) return;
    const data: Omit<ChatTurnRequest, "requestId"> = {
      goal: draft.goal,
      teamId: team.id,
      ...(chat ? { chatId: chat.id, parentRunId: lastTurn?.runId } : {
        ...(project ? { projectId: project.id } : { folder: draft.folder?.folder }),
        ...(folder?.workspaceKind === "git_worktree" && draft.targetBranch.trim()
          ? { targetBranch: draft.targetBranch.trim() } : {}),
      }),
    };
    const fingerprint = JSON.stringify(data);
    const retry = retries.current.get(key);
    const requestId = retry?.fingerprint === fingerprint ? retry.requestId : submissionId();
    const request = { ...data, requestId };
    const turn = {
      requestId, goal: draft.goal, teamId: team.id, teamName: team.name,
      folder: { folder: folder.folder, workspaceKind: folder.workspaceKind },
      projectId: selectedProjectId,
    };
    function restoreDraft() {
      setDrafts((current) => {
        const nextDraft = current[key] ?? emptyDraft;
        return nextDraft.goal ? current : { ...current, [key]: { ...nextDraft, goal: turn.goal } };
      });
    }
    retries.current.set(key, { fingerprint, requestId });
    submissions.current.add(key);
    setSubmitting(new Set(submissions.current));
    setErrors((current) => ({ ...current, [key]: null }));
    setPendingTurns((current) => ({ ...current, [key]: { ...turn, state: "sending" } }));
    setDrafts((current) => ({ ...current, [key]: { ...draft, goal: "" } }));
    followTranscript.current = true;
    setShowJump(false);
    try {
      let result = await api.submitChatTurn(request);
      while (result.status === "confirmation_required") {
        setPendingTurns((current) => ({ ...current, [key]: { ...turn, state: "confirming" } }));
        const accepted = await confirm(result.reason, {
          title: "接续上一轮", kind: "warning", okLabel: "继续", cancelLabel: "取消",
        });
        if (!accepted) {
          setPendingTurns(({ [key]: _cancelled, ...rest }) => rest);
          restoreDraft();
          return;
        }
        setPendingTurns((current) => ({ ...current, [key]: { ...turn, state: "sending" } }));
        result = await api.submitChatTurn({ ...request, confirmation: result.confirmation });
      }
      const { chatId, runId } = result;
      setPendingTurns(({ [key]: _sent, ...rest }) => {
        if (rest[chatId]) return rest;
        return { ...rest, [chatId]: { ...turn, state: "accepted", runId } };
      });
      retries.current.delete(key);
      if (chatId !== key) {
        setDrafts((current) => {
          const { [key]: nextDraft, ...rest } = current;
          if (!nextDraft?.goal) return rest;
          if (rest[chatId]?.goal) return current;
          return { ...rest, [chatId]: { ...emptyDraft, goal: nextDraft.goal } };
        });
        if (selectedRef.current === key) {
          selectedRef.current = chatId;
          setSelected(chatId);
        }
      }
      void refreshHistory();
    } catch (reason) {
      setPendingTurns((current) => ({ ...current, [key]: { ...turn, state: "failed", reason: String(reason) } }));
      restoreDraft();
      void refreshHistory();
    } finally {
      submissions.current.delete(key);
      setSubmitting(new Set(submissions.current));
    }
  }

  const folderName = folder ? folderDisplayName(folder.folder) : undefined;
  const headerPath = chat?.workspace ?? project?.folder ?? pending?.folder.folder;
  const chatTitle = chat?.title ?? (project ? "新对话" : "临时对话");

  async function deleteConversation(item: ChatSummary) {
    if (deletionPending.current) return;
    deletionPending.current = true;
    setDeletingChat(item.id);
    setDeleteError(null);
    try {
      const confirmed = await confirm(`删除「${item.title}」的历史记录？项目文件和工作区会保留。`, {
        title: "删除对话", kind: "warning", okLabel: "删除", cancelLabel: "取消",
      });
      if (!confirmed) return;
      await api.deleteChat(item.id);
      await historyRequest.current;
      const runs = new Set(item.turns.map((turn) => turn.runId));
      setHistory((current) => ({
        chats: current.chats.filter((chat) => chat.id !== item.id),
        runs: current.runs.filter((run) => !runs.has(run.id)),
      }));
      setPendingTurns(({ [item.id]: _removed, ...rest }) => rest);
      setDrafts(({ [item.id]: _removed, ...rest }) => rest);
      retries.current.delete(item.id);
      if (selectedRef.current === item.id) {
        navigateChat(item.projectId ? projectDraftKey(item.projectId) : temporaryDraft);
      }
      await refreshHistory();
    } catch (reason) {
      setDeleteError(`删除对话失败：${String(reason)}`);
    } finally {
      deletionPending.current = false;
      setDeletingChat(null);
    }
  }

  function chatRow(item: ChatSummary) {
    const latest = item.turns.at(-1);
    const running = item.turns.some((turn) => isActive(turn.state) || !turn.readyForContinuation);
    const locked = running || submitting.has(item.id) || pendingTurns[item.id]?.state === "accepted";
    const current = selected === item.id && !detail;
    return <div key={item.id} className={`chat-history-row${current ? " active" : ""}`}>
      <button className="chat-history-open" aria-current={current ? "page" : undefined} onClick={() => navigateChat(item.id)}>
        <MessageSquare size={15} />
        <span className="run-copy"><strong>{item.title}</strong>{latest && <small>{latest.teamName} · {runStateLabel(latest.state, latest.outcome)}</small>}</span>
      </button>
      <button type="button" className="chat-history-delete" aria-label={`删除对话 ${item.title}`}
        title={locked ? "请等待任务结束后再删除" : "删除对话"}
        disabled={locked || deletingChat !== null} onClick={() => void deleteConversation(item)}>
        {deletingChat === item.id ? <LoaderCircle size={14} className="spin" /> : <Trash2 size={14} />}
      </button>
    </div>;
  }

  return <div className="app-shell chat-home" hidden={!active}>
    <div className="chat-mobile-bar">
      <button type="button" className="chat-action" aria-expanded={sidebarOpen} aria-controls="chat-sidebar"
        onClick={() => setSidebarOpen((open) => !open)}><PanelLeft size={18} />项目与对话</button>
    </div>
    <aside id="chat-sidebar" aria-label="项目与对话" className="sidebar chat-sidebar" data-open={sidebarOpen}>
      <div className="brand">
        <div className="brand-mark"><img src="/archmage-icon.png" alt="" /></div>
        <div><strong>Archmage</strong><span>智能体工作台</span></div>
      </div>
      <div className="chat-sidebar-scroll">
        {deleteError && <p className="chat-delete-error" role="alert">{deleteError}</p>}
        <div className="chat-sidebar-section">
          <h2 className="section-label">项目</h2>
          <button type="button" className="chat-action chat-project-create" disabled={!desktop} onClick={() => {
              initialSelectionHandled.current = true;
              setShowProjectDialog(true);
            }}><FolderPlus size={16} />新建项目</button>
        </div>
        {projects.map((item) => {
          const expanded = !collapsedProjects.has(item.id);
          const key = projectDraftKey(item.id);
          const groupId = `project-chats-${item.id}`;
          return <section className="chat-project-group" key={item.id}>
            <div className={`chat-project-heading${selectedProjectId === item.id && !detail ? " active" : ""}`}>
              <button className="chat-project-toggle" aria-expanded={expanded} aria-controls={groupId}
                title={item.folder} onClick={() => setCollapsedProjects((current) => {
                  const next = new Set(current);
                  if (next.has(item.id)) next.delete(item.id);
                  else next.add(item.id);
                  return next;
                })}>
                <ChevronRight size={13} /><Folder size={15} /><span>{item.name}</span>
              </button>
              <button className="chat-project-add" aria-label={`在 ${item.name} 中新建对话`} title="新建对话"
                aria-current={selected === key && !detail ? "page" : undefined}
                disabled={submitting.has(key)} onClick={() => startProjectConversation(item.id)}>
                <Plus size={15} />
              </button>
            </div>
            <nav id={groupId} className="run-list chat-project-conversations" aria-label={`${item.name}的对话`} hidden={!expanded}>
              {history.chats.filter((entry) => entry.projectId === item.id).map(chatRow)}
            </nav>
          </section>;
        })}
        <h2 className="section-label">临时对话</h2>
        <button className={`new-run chat-temporary-create ${selected === temporaryDraft && !detail ? "active" : ""}`}
          aria-current={selected === temporaryDraft && !detail ? "page" : undefined}
          disabled={submitting.has(temporaryDraft)} onClick={() => navigateChat(temporaryDraft)}>
          <Plus size={15} />新建临时对话
        </button>
        <nav className="run-list" aria-label="临时对话历史">
          {temporaryChats.map(chatRow)}
        </nav>
        {legacyRuns.length > 0 && <>
          <h2 className="section-label">历史运行</h2>
          <nav className="run-list" aria-label="历史运行">
            {legacyRuns.map((run) => <button key={run.id} className={detailRunId === run.id ? "active" : ""}
              aria-current={detailRunId === run.id ? "page" : undefined}
              onClick={() => { initialSelectionHandled.current = true; setSidebarOpen(false); onOpenRun({ runId: run.id }); }}>
              <History size={15} />
              <span className="run-copy"><strong>{run.goal}</strong><small>{runStateLabel(run.state)}</small></span>
            </button>)}
          </nav>
        </>}
      </div>
      <div className="sidebar-bottom">
        <button className="new-run settings-nav" onClick={() => { setSidebarOpen(false); onSettings(); }}><Settings size={17} />设置</button>
      </div>
    </aside>
    {showProjectDialog && <ProjectCreateDialog onCreated={projectCreated} onDismiss={() => setShowProjectDialog(false)} />}

    {detail ? <main className="workspace chat-workbench">
      <button className="chat-action chat-back" onClick={onReturnToChat}><ArrowLeft size={15} />返回对话</button>
      {detail}
    </main> : <main className={isNewChat ? "chat-main chat-main-draft" : "chat-main"}>
      <header className="chat-header">
        <span className="chat-header-title">{project && <span className="chat-header-project">{project.name}<ChevronRight size={13} /></span>}<span>{chatTitle}</span></span>
        {headerPath && <span className="chat-header-path" title={headerPath}>
          {chat?.branch ? <GitBranch size={13} /> : <Folder size={13} />}<span>{chat?.branch ?? folderName}</span>
        </span>}
      </header>
      {historyError && <div className="chat-history-error" role="alert">
        {historyError}<button className="chat-action" onClick={() => void refreshHistory()}>重试读取</button>
      </div>}
      {projectsError && <div className="chat-history-error" role="alert">
        {projectsError}<button className="chat-action" onClick={() => void refreshProjects()}>重试读取项目</button>
      </div>}
      <div className="chat-scroll" ref={scroller} onScroll={(event) => {
        const element = event.currentTarget;
        const isNearBottom = element.scrollHeight - element.scrollTop - element.clientHeight < 100;
        followTranscript.current = isNearBottom;
        setShowJump(!isNearBottom);
      }}>
        {showTranscript ? <div className="chat-transcript" ref={transcript} role="region" aria-label="群聊消息">
          {chat?.turns.map((turn) => <ChatTurnMessage key={turn.runId} turn={turn}
            workspaceKind={chat.workspaceKind}
            onRefresh={() => void refreshHistory()} />)}
          {visiblePending && <article className="chat-turn" aria-live="polite">
            <ChatUserMessage goal={visiblePending.goal} teamName={visiblePending.teamName}
              state={visiblePending.state === "failed" ? "failed" : "created"} label={submissionLabels[visiblePending.state]} />
            {visiblePending.state === "failed" && <p className="chat-turn-status chat-turn-reason" role="alert">{visiblePending.reason}</p>}
          </article>}
        </div> : isNewChat ? <div className="chat-empty">
          <div className="chat-empty-icon"><img src="/archmage-wizard-cutout.png" alt="" /></div>
          <h1>{project ? `在${project.name}中开始任务` : "把任务交给你的团队"}</h1>
          <p>{project ? "选择团队，描述你想在这个项目里完成的任务。" : "选一个文件夹和团队，描述你想完成的任务。"}</p>
          <div className="chat-empty-hints" aria-hidden="true">
            <span><kbd>Enter</kbd> 发送任务</span>
            <span><kbd>Shift</kbd> + <kbd>Enter</kbd> 换行</span>
          </div>
        </div> : <div className="chat-loading" role="status"><LoaderCircle className="spin" size={20} />正在读取对话</div>}
      </div>
      {(isNewChat || showTranscript) && <div className="chat-composer-area">
        {showJump && <button className="chat-jump" aria-label="跳至最新回复" onClick={() => {
          followTranscript.current = true;
          setShowJump(false);
          if (scroller.current) scroller.current.scrollTop = scroller.current.scrollHeight;
        }}><ArrowDown size={16} /></button>}
        <form aria-label="发送任务" onSubmit={(event) => {
          event.preventDefault();
          void send();
        }}>
          <div className="chat-composer-shell">
            <div className="chat-composer-topbar">
              <label className="chat-team-picker">
                <span>Team</span>
                <select className="chat-chip chat-team" title={team?.name} disabled={!desktop || busy || setupLoading || !teams.length}
                  value={team?.id ?? ""} onChange={(event) => updateDraft(selected, { teamId: event.target.value })}>
                  <option value="" disabled>{setupLoading ? "正在读取 Team…" : "选择 Team"}</option>
                  {teams.map((item) => <option key={item.id} value={item.id}>{item.name}</option>)}
                </select>
              </label>
              <span className="chat-composer-mode" aria-hidden="true">Enter 发送 · Shift+Enter 换行</span>
            </div>
            <div className="chat-composer">
              <textarea ref={input} aria-label="任务消息" rows={3} value={draft.goal}
                placeholder={chat ? "继续交给团队的任务…" : "描述要完成的任务…"}
                onChange={(event) => updateDraft(selected, { goal: event.target.value })}
                onCompositionStart={() => { isComposing.current = true; }}
                onCompositionEnd={() => { isComposing.current = false; }}
                onKeyDown={(event) => {
                  if (event.key !== "Enter" || event.shiftKey || event.nativeEvent.isComposing || isComposing.current || event.keyCode === 229) return;
                  event.preventDefault();
                  void send();
                }} />
              <div className="chat-composer-tools">
                {chat || isProjectDraft || visiblePending?.state === "accepted" ? <span className="chat-chip chat-folder" title={folder?.folder}><Folder size={14} /><span>{folderName}</span></span>
                  : <button type="button" className="chat-chip chat-folder" aria-label="选择文件夹" title={draft.folder?.folder}
                    disabled={!desktop || busy || selectingFolder} onClick={() => void chooseFolder()}>
                    {selectingFolder ? <LoaderCircle className="spin" size={14} /> : <Folder size={14} />}
                    <span>{folderName ?? "选择文件夹"}</span>
                  </button>}
                {isNewChat && folder?.workspaceKind === "git_worktree" && <details className="chat-branch">
                  <summary className="chat-chip"><SlidersHorizontal size={14} />高级选项</summary>
                  <label className="chat-branch-field">新建分支（可选）
                    <input value={draft.targetBranch} disabled={busy} placeholder="留空则不新建分支"
                      onChange={(event) => updateDraft(selected, { targetBranch: event.target.value })} />
                  </label>
                </details>}
                <button type="submit" className="chat-send" aria-label="发送任务" title="发送任务"
                  disabled={!canSend}><ArrowUp size={18} /></button>
              </div>
            </div>
          </div>
        </form>
        <div className="chat-composer-status">
          {folder && <span>{folderMode(folder.workspaceKind)}{chat?.branch && ` · ${chat.branch}`}</span>}
          {lastTurn && <button className="chat-action" onClick={() => document.getElementById(`turn-${lastTurn.runId}`)?.scrollIntoView?.({ block: "start" })}>接续上一轮</button>}
          {chat && matchingProject && <button className="chat-action" disabled={assigningChat !== null}
            onClick={() => void assignProject(chat.id, matchingProject.id)}>
            {assigningChat === chat.id ? "正在归入项目…" : `归入${matchingProject.name}`}
          </button>}
          {previousTurnBusy && <span role="status">{isActive(lastTurn?.state) ? "上一轮正在运行，可先输入草稿" : "正在确认工作区，可以先输入草稿"}</span>}
          {!desktop && <span>请在 Archmage 桌面应用中发送任务</span>}
          {setupError && <span role="alert">{setupError} <button className="chat-action" onClick={() => setSetupRevision((value) => value + 1)}>重新检查</button></span>}
          {setup && !setupLoading && !teams.length && <span>还没有可执行的 Team <button className="chat-action" onClick={onManageTeams}>团队管理</button></span>}
          {!!teamChoice && !team && !setupLoading && !!teams.length && <span>上次使用的 Team 已不可用，请重新选择</span>}
          {!!bindingIssues.length && <span>{bindingIssues.join("；")} <button className="chat-action" onClick={onManageCapabilities}>配置 Capability</button></span>}
          {errors[selected] && <span className="chat-error" role="alert">{errors[selected]}</span>}
        </div>
      </div>}
    </main>}
  </div>;
}

function submissionId(): string {
  if (typeof crypto.randomUUID === "function") return crypto.randomUUID();
  const bytes = crypto.getRandomValues(new Uint8Array(16));
  bytes[6] = (bytes[6] & 0x0f) | 0x40;
  bytes[8] = (bytes[8] & 0x3f) | 0x80;
  const hex = Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");
  return [hex.slice(0, 8), hex.slice(8, 12), hex.slice(12, 16), hex.slice(16, 20), hex.slice(20)].join("-");
}
