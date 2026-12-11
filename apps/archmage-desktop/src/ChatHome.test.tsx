// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ChatHome } from "./ChatHome";
import type { ChatTurnResponse } from "./chatModel";

const { api, open, confirm } = vi.hoisted(() => ({
  api: {
    listChats: vi.fn(), deleteChat: vi.fn(), listRuns: vi.fn(), listTeams: vi.fn(), getAgentManagement: vi.fn(),
    listProjects: vi.fn(), createProject: vi.fn(), assignChatProject: vi.fn(),
    inspectChatFolder: vi.fn(), submitChatTurn: vi.fn(), onRunEvent: vi.fn(),
    snapshot: vi.fn(), events: vi.fn(), attemptResults: vi.fn(), cancelRun: vi.fn(),
    revealWorkspace: vi.fn(),
  },
  open: vi.fn(),
  confirm: vi.fn(),
}));

vi.mock("./api", () => ({ api }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open, confirm }));

const lastTurn = {
  requestId: "message-1", runId: "run-1", parentRunId: null, goal: "准备导出脚本", teamId: "dev",
  teamName: "开发团队", state: "completed", outcome: "approved", createdAt: "2026-12-08T01:00:00Z",
  readyForContinuation: true,
};
const existingChat = { id: "chat-1", title: "导出脚本", folder: "/scripts", workspace: "/scripts", workspaceKind: "folder", branch: null, turns: [lastTurn] };
const scriptsProject = { id: "project-scripts", name: "脚本工具", folder: "/scripts", workspaceKind: "folder" };
const props = { active: true, onSettings: vi.fn(), onManageTeams: vi.fn(), onManageCapabilities: vi.fn(), onOpenRun: vi.fn(), onReturnToChat: vi.fn() };

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((resolvePromise, rejectPromise) => {
    resolve = resolvePromise;
    reject = rejectPromise;
  });
  return { promise, resolve, reject };
}

beforeEach(() => {
  vi.resetAllMocks();
  api.listChats.mockResolvedValue([existingChat]);
  api.listProjects.mockResolvedValue([]);
  api.listRuns.mockResolvedValue([]);
  api.listTeams.mockResolvedValue([
    { id: "dev", name: "开发团队", graph: { nodes: [] } },
    { id: "test", name: "测试团队", graph: { nodes: [] } },
  ]);
  api.getAgentManagement.mockResolvedValue({ bindings: [], instances: [] });
  api.onRunEvent.mockResolvedValue(vi.fn());
  api.snapshot.mockResolvedValue({ nodes: [], capabilityConfigurations: {} });
  api.events.mockResolvedValue([]);
  api.attemptResults.mockResolvedValue([]);
});
afterEach(cleanup);

describe("chat task home", () => {
  it("shows a new message before submission or history finishes and reconciles it only once", async () => {
    const response = deferred<ChatTurnResponse>();
    const history = deferred<Array<typeof existingChat>>();
    api.listProjects.mockResolvedValue([scriptsProject]);
    api.submitChatTurn.mockReturnValue(response.promise);
    render(<ChatHome {...props} />);
    fireEvent.click(await screen.findByRole("button", { name: "在 脚本工具 中新建对话" }));
    const input = screen.getByRole<HTMLTextAreaElement>("textbox", { name: "任务消息" });
    const goal = "立即显示第一条任务";
    fireEvent.change(input, { target: { value: goal } });
    const button = screen.getByRole<HTMLButtonElement>("button", { name: "发送任务" });
    await waitFor(() => expect(button.disabled).toBe(false));
    api.listChats.mockReturnValue(history.promise);
    fireEvent.click(button);

    expect(within(screen.getByRole("region", { name: "群聊消息" })).getByText(goal)).toBeTruthy();
    expect(screen.getByText("正在发送")).toBeTruthy();
    expect(input.value).toBe("");
    expect(input.disabled).toBe(false);
    fireEvent.change(input, { target: { value: "下一条草稿" } });
    fireEvent.keyDown(input, { key: "Enter" });
    expect(api.submitChatTurn).toHaveBeenCalledTimes(1);

    await act(async () => response.resolve({ status: "accepted", chatId: "new-chat", runId: "run-new" }));
    expect(screen.getByText("已发送")).toBeTruthy();
    expect(screen.getByRole<HTMLTextAreaElement>("textbox", { name: "任务消息" }).value).toBe("下一条草稿");
    expect(within(screen.getByRole("region", { name: "群聊消息" })).getAllByText(goal)).toHaveLength(1);
    const requestId = api.submitChatTurn.mock.calls[0][0].requestId;
    await act(async () => history.resolve([{
      ...existingChat, id: "new-chat",
      turns: [{ ...lastTurn, requestId, runId: "run-new", goal }],
    }]));
    expect(screen.queryByText("已发送")).toBeNull();
    expect(within(screen.getByRole("region", { name: "群聊消息" })).getAllByText(goal)).toHaveLength(1);
  });

  it("keeps a newer draft and shows the reason on a failed optimistic message", async () => {
    const response = deferred<ChatTurnResponse>();
    api.submitChatTurn.mockReturnValue(response.promise);
    render(<ChatHome {...props} />);
    fireEvent.click(await screen.findByRole("button", { name: /^导出脚本/ }));
    const input = screen.getByRole<HTMLTextAreaElement>("textbox", { name: "任务消息" });
    fireEvent.change(input, { target: { value: "本次提交" } });
    fireEvent.click(screen.getByRole("button", { name: "发送任务" }));
    expect(screen.getByText("本次提交")).toBeTruthy();
    fireEvent.change(input, { target: { value: "新草稿" } });
    await act(async () => response.reject("工作区暂不可用"));
    expect(screen.getByText("发送失败")).toBeTruthy();
    expect(screen.getByRole("alert").textContent).toBe("工作区暂不可用");
    expect(input.value).toBe("新草稿");
  });

  it("removes a selected project chat after confirmation and returns to the same project", async () => {
    api.listProjects.mockResolvedValue([scriptsProject]);
    api.listChats.mockResolvedValue([{ ...existingChat, projectId: scriptsProject.id }]);
    api.listRuns.mockResolvedValue([{ id: lastTurn.runId, goal: lastTurn.goal, state: "completed" }]);
    api.deleteChat.mockImplementation(async () => {
      api.listChats.mockResolvedValue([]);
      api.listRuns.mockResolvedValue([]);
    });
    confirm.mockResolvedValueOnce(false).mockResolvedValueOnce(true);
    render(<ChatHome {...props} />);
    fireEvent.click(await screen.findByRole("button", { name: /^导出脚本/ }));
    const remove = screen.getByRole("button", { name: "删除对话 导出脚本" });
    fireEvent.click(remove);
    await waitFor(() => expect((remove as HTMLButtonElement).disabled).toBe(false));
    expect(api.deleteChat).not.toHaveBeenCalled();
    fireEvent.click(remove);
    await waitFor(() => expect(screen.queryByRole("button", { name: /^导出脚本/ })).toBeNull());
    expect(api.deleteChat).toHaveBeenCalledWith(existingChat.id);
    expect(screen.queryByRole("button", { name: /^准备导出脚本/ })).toBeNull();
    expect(await screen.findByRole("button", { name: "在 脚本工具 中新建对话" })).toBeTruthy();
  });

  it("keeps deletion unavailable while a chat is running", async () => {
    api.listChats.mockResolvedValue([{ ...existingChat, turns: [{ ...lastTurn, state: "running", readyForContinuation: false }] }]);
    render(<ChatHome {...props} />);
    expect((await screen.findByRole<HTMLButtonElement>("button", { name: "删除对话 导出脚本" })).disabled).toBe(true);
  });

  it("creates a project before sending and inherits its folder for the first message", async () => {
    open.mockResolvedValue("/scripts");
    api.createProject.mockResolvedValue({ ...scriptsProject, name: "scripts" });
    api.submitChatTurn.mockRejectedValue("test transport error");
    render(<ChatHome {...props} />);
    fireEvent.click(screen.getByRole("button", { name: "新建项目" }));
    const dialog = within(screen.getByRole("dialog", { name: "新建项目" }));
    fireEvent.click(dialog.getByRole("button", { name: "选择项目文件夹" }));
    const name = dialog.getByRole<HTMLInputElement>("textbox", { name: "项目名称" });
    await waitFor(() => expect(name.value).toBe("scripts"));
    fireEvent.click(dialog.getByRole("button", { name: "创建项目" }));
    await screen.findByRole("button", { name: "在 scripts 中新建对话" });
    expect(api.createProject).toHaveBeenCalledWith("scripts", "/scripts");
    expect(api.submitChatTurn).not.toHaveBeenCalled();
    expect(screen.queryByRole("button", { name: "选择文件夹" })).toBeNull();
    fireEvent.change(screen.getByRole("textbox", { name: "任务消息" }), { target: { value: "整理脚本" } });
    fireEvent.click(screen.getByRole("button", { name: "发送任务" }));
    await waitFor(() => expect(api.submitChatTurn).toHaveBeenCalledWith({
      requestId: expect.any(String), projectId: scriptsProject.id, goal: "整理脚本", teamId: "dev",
    }));
  });

  it("keeps separate new conversation drafts for projects and temporary conversations", async () => {
    api.listProjects.mockResolvedValue([scriptsProject, { id: "project-docs", name: "文档工程", folder: "/docs", workspaceKind: "git_worktree" }]);
    render(<ChatHome {...props} />);
    const scripts = await screen.findByRole("button", { name: "在 脚本工具 中新建对话" });
    const docs = screen.getByRole("button", { name: "在 文档工程 中新建对话" });
    const input = screen.getByRole<HTMLTextAreaElement>("textbox", { name: "任务消息" });
    fireEvent.click(scripts);
    fireEvent.change(input, { target: { value: "脚本草稿" } });
    fireEvent.click(docs);
    expect(input.value).toBe("");
    expect(screen.getByLabelText("新建分支（可选）")).toBeTruthy();
    fireEvent.change(input, { target: { value: "文档草稿" } });
    fireEvent.click(screen.getByRole("button", { name: "新建临时对话" }));
    expect(input.value).toBe("");
    expect(screen.getByRole("button", { name: "选择文件夹" })).toBeTruthy();
    fireEvent.change(input, { target: { value: "临时草稿" } });
    fireEvent.click(scripts);
    expect(input.value).toBe("脚本草稿");
    fireEvent.click(docs);
    expect(input.value).toBe("文档草稿");
    fireEvent.click(screen.getByRole("button", { name: "新建临时对话" }));
    expect(input.value).toBe("临时草稿");
  });

  it("assigns an ungrouped chat to its matching project and keeps the open draft", async () => {
    api.listProjects.mockResolvedValue([scriptsProject, { id: "project-other", name: "其他项目", folder: "/other", workspaceKind: "folder" }]);
    api.assignChatProject.mockImplementation(async () => {
      api.listChats.mockResolvedValue([{ ...existingChat, projectId: scriptsProject.id }]);
    });
    render(<ChatHome {...props} />);
    fireEvent.click(await screen.findByRole("button", { name: /^导出脚本/ }));
    const input = screen.getByRole<HTMLTextAreaElement>("textbox", { name: "任务消息" });
    fireEvent.change(input, { target: { value: "保留这个续写草稿" } });
    expect(screen.queryByRole("button", { name: "归入其他项目" })).toBeNull();
    fireEvent.click(await screen.findByRole("button", { name: "归入脚本工具" }));
    await waitFor(() => expect(api.assignChatProject).toHaveBeenCalledWith(existingChat.id, scriptsProject.id));
    const conversations = await screen.findByRole("navigation", { name: "脚本工具的对话" });
    await waitFor(() => expect(within(conversations).getByRole("button", { name: /^导出脚本/ })).toBeTruthy());
    expect(input.value).toBe("保留这个续写草稿");
    expect(screen.queryByRole("button", { name: "归入脚本工具" })).toBeNull();
  });

  it("starts in a new chat and submits a plain folder without a Git branch", async () => {
    open.mockResolvedValue("/project");
    api.inspectChatFolder.mockResolvedValue({ folder: "/project", workspaceKind: "folder" });
    api.submitChatTurn.mockRejectedValue("test transport error");
    render(<ChatHome {...props} />);
    const input = screen.getByRole("textbox", { name: "任务消息" });
    const team = screen.getByRole("combobox", { name: "Team" });
    const messageBox = input.closest(".chat-composer");
    expect(messageBox).not.toBeNull();
    expect(messageBox!.contains(team)).toBe(false);
    expect(team.compareDocumentPosition(messageBox!) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    fireEvent.change(input, { target: { value: "整理文件" } });
    fireEvent.click(screen.getByRole("button", { name: "选择文件夹" }));
    await screen.findByText("直接在所选文件夹中执行");
    expect(screen.queryByLabelText("新建分支（可选）")).toBeNull();
    fireEvent.keyDown(input, { key: "Enter", isComposing: true });
    expect(api.submitChatTurn).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "发送任务" }));
    await screen.findByText("test transport error");
    fireEvent.click(screen.getByRole("button", { name: "发送任务" }));
    await waitFor(() => expect(api.submitChatTurn).toHaveBeenCalledTimes(2));
    const first = api.submitChatTurn.mock.calls[0][0];
    expect(first).toEqual({ requestId: expect.any(String), folder: "/project", goal: "整理文件", teamId: "dev" });
    expect(api.submitChatTurn.mock.calls[1][0]).toEqual(first);
  });

  it("switches the team for a new Run while retaining the parent and draft through settings", async () => {
    api.submitChatTurn.mockResolvedValue({ status: "accepted", chatId: "chat-1", runId: "run-2" });
    const { rerender } = render(<ChatHome {...props} />);
    fireEvent.click(await screen.findByRole("button", { name: /^导出脚本/ }));
    const composer = within(screen.getByRole("form", { name: "发送任务" }));
    expect(composer.getByRole<HTMLSelectElement>("combobox", { name: "Team" }).value).toBe("dev");
    fireEvent.change(composer.getByRole("combobox", { name: "Team" }), { target: { value: "test" } });
    fireEvent.change(composer.getByRole("textbox", { name: "任务消息" }), { target: { value: "给刚才的改动补测试" } });
    rerender(<ChatHome {...props} active={false} />);
    rerender(<ChatHome {...props} />);
    expect(composer.getByRole<HTMLTextAreaElement>("textbox", { name: "任务消息" }).value).toBe("给刚才的改动补测试");
    await waitFor(() => expect(composer.getByRole<HTMLButtonElement>("button", { name: "发送任务" }).disabled).toBe(false));
    fireEvent.click(composer.getByRole("button", { name: "发送任务" }));
    await waitFor(() => expect(api.submitChatTurn).toHaveBeenCalledWith({
      requestId: expect.any(String), chatId: "chat-1", parentRunId: "run-1", goal: "给刚才的改动补测试", teamId: "test",
    }));
  });

  it("only sends the continuation confirmation after the user accepts it", async () => {
    api.listChats.mockResolvedValue([{ ...existingChat, turns: [{ ...lastTurn, state: "failed" }] }]);
    api.submitChatTurn
      .mockResolvedValueOnce({ status: "confirmation_required", reason: "基于现有改动继续？", confirmation: "proof" })
      .mockResolvedValueOnce({ status: "accepted", chatId: "chat-1", runId: "run-2" });
    confirm.mockResolvedValue(true);
    render(<ChatHome {...props} />);
    fireEvent.click(await screen.findByRole("button", { name: /^导出脚本/ }));
    fireEvent.change(screen.getByRole("textbox", { name: "任务消息" }), { target: { value: "修复中断后的改动" } });
    fireEvent.click(screen.getByRole("button", { name: "发送任务" }));
    await waitFor(() => expect(api.submitChatTurn).toHaveBeenCalledTimes(2));
    expect(api.submitChatTurn.mock.calls[1][0]).toEqual({ ...api.submitChatTurn.mock.calls[0][0], confirmation: "proof" });
  });

  it("restores the submitted draft when continuation confirmation is declined", async () => {
    api.submitChatTurn.mockResolvedValue({ status: "confirmation_required", reason: "基于现有改动继续？", confirmation: "proof" });
    const choice = deferred<boolean>();
    confirm.mockReturnValue(choice.promise);
    render(<ChatHome {...props} />);
    fireEvent.click(await screen.findByRole("button", { name: /^导出脚本/ }));
    const input = screen.getByRole<HTMLTextAreaElement>("textbox", { name: "任务消息" });
    fireEvent.change(input, { target: { value: "接着修复" } });
    fireEvent.click(screen.getByRole("button", { name: "发送任务" }));
    expect(await screen.findByText("等待确认")).toBeTruthy();
    await act(async () => choice.resolve(false));
    expect(screen.queryByText("等待确认")).toBeNull();
    expect(input.value).toBe("接着修复");
    expect(api.submitChatTurn).toHaveBeenCalledTimes(1);
  });

  it("shows persisted routing decisions and their delivery in the conversation", async () => {
    api.snapshot.mockResolvedValue({
      id: "run-1", state: "completed", team: { graph: { mode: "routed" } },
      capabilityConfigurations: { reviewer: { displayName: "代码审阅员" } },
      nodes: [{ id: "review", key: "reviewer", state: "succeeded" }],
      flowDeliveries: [{ sequence: 1, attemptId: "attempt-1", state: "completed" }],
    });
    api.events.mockResolvedValue([
      { sequence: 1, event_type: "routing.started", payload: { sequence: 1 } },
      { sequence: 2, event_type: "routing.decided", payload: { sequence: 1, decision: { action: "dispatch", capability_id: "reviewer", artifact_ids: [], reason: "用户只要求审阅" } } },
      { sequence: 3, event_type: "routing.decided", payload: { sequence: 2, decision: { action: "complete", artifact_ids: ["review-result"], reason: "已收到审阅结果" } } },
    ]);
    api.attemptResults.mockResolvedValue([{
      nodeId: "review", attemptId: "attempt-1", resultArtifactId: "review-result", output: { summary: "审阅通过" },
    }]);
    render(<ChatHome {...props} />);
    fireEvent.click(await screen.findByRole("button", { name: /^导出脚本/ }));
    await screen.findByText("审阅通过");
    fireEvent.click(screen.getByRole("button", { name: "运行详情" }));
    const routing = await screen.findByRole("region", { name: "交付与流转" });
    expect(within(routing).getByText("你 → Archmage → 代码审阅员")).toBeTruthy();
    expect(within(routing).getByText("代码审阅员 → Archmage → 你")).toBeTruthy();
    expect(within(routing).getByText("用户只要求审阅")).toBeTruthy();
    expect(within(routing).getByText("选择完成")).toBeTruthy();
    expect(within(routing).getByText("已收到审阅结果")).toBeTruthy();
    const links = within(routing).getAllByRole("link", { name: /代码审阅员/ });
    expect(links).toHaveLength(2);
    expect(links[0].getAttribute("href")).toBe(links[1].getAttribute("href"));
  });

  it.each([[1, "Archmage 正在判断下一步"], [2, "Archmage 正在判断是否已解答"]])("shows routing phase %s", async (sequence, status) => {
    api.listChats.mockResolvedValue([{ ...existingChat, turns: [{ ...lastTurn, state: "running" }] }]);
    api.snapshot.mockResolvedValue({ state: "running", team: { graph: { mode: "routed" } }, nodes: [], capabilityConfigurations: {} });
    api.events.mockResolvedValue([{ sequence: 1, event_type: "routing.started", payload: { sequence } }]);

    render(<ChatHome {...props} />);
    fireEvent.click(await screen.findByRole("button", { name: /^导出脚本/ }));
    expect(await screen.findByText(status)).toBeTruthy();
    expect(screen.queryByText("等待 Capability 回复")).toBeNull();
  });

  it.each([undefined, "核对回归测试"])("shows useful execution details with plan %s", async (plan) => {
    api.listChats.mockResolvedValue([{ ...existingChat, turns: [{ ...lastTurn, state: "running", readyForContinuation: false }] }]);
    api.snapshot.mockResolvedValue({
      id: "run-1", state: "running", team: { graph: { mode: "routed" } }, capabilityConfigurations: {},
      nodes: [{ id: "node-1", key: "coder", state: "running" }],
    });
    api.events.mockResolvedValue([
      { sequence: 1, event_type: "node.failed", node_id: "node-1", attempt_id: "aborted", payload: { reason: "连接已断开" } },
      { sequence: 2, event_type: "node.started", node_id: "node-1", attempt_id: "active", payload: {} },
      { sequence: 3, event_type: "agent.progress", node_id: "node-1", attempt_id: "active", payload: { kind: "status", label: "Turn started", status: "running" } },
      { sequence: 4, event_type: "agent.progress", node_id: "node-1", attempt_id: "active", payload: { kind: "tool", label: "Run command", status: "failed" } },
      { sequence: 5, event_type: "agent.progress", node_id: "node-1", attempt_id: "active", payload: { kind: "tool", label: "File changes", status: "completed" } },
      { sequence: 6, event_type: "agent.progress", node_id: "node-1", attempt_id: "active", payload: { kind: "message", label: "Agent message", text: "正在检查改动" } },
      ...(plan ? [
        { sequence: 7, event_type: "agent.progress", node_id: "node-1", attempt_id: "active", payload: { kind: "plan", label: "Plan updated", text: "读取原始任务" } },
        { sequence: 8, event_type: "agent.progress", node_id: "node-1", attempt_id: "active", payload: { kind: "plan", label: "Plan updated", text: plan } },
      ] : []),
    ]);
    render(<ChatHome {...props} />);
    fireEvent.click(await screen.findByRole("button", { name: /^导出脚本/ }));
    expect(await screen.findByText("Coder 正在执行")).toBeTruthy();
    expect(screen.queryByRole("region", { name: "Coder 的回复" })).toBeNull();
    expect(screen.queryByText("正在检查改动")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "查看执行详情" }));
    expect(screen.getByText("正在检查改动")).toBeTruthy();
    expect(screen.queryAllByText(/Turn started|Run command|File changes|计划和执行活动|读取原始任务/)).toHaveLength(0);
    if (plan) {
      expect(screen.getByRole("heading", { name: "执行计划" })).toBeTruthy();
      expect(screen.getByText(plan)).toBeTruthy();
    } else {
      expect(screen.queryByRole("heading", { name: "执行计划" })).toBeNull();
    }
    fireEvent.click(screen.getByRole("button", { name: "运行详情" }));
    fireEvent.click(screen.getByText("Coder · 失败"));
    expect(screen.getByText("连接已断开")).toBeTruthy();
  });

  it("keeps a routing failure visible in run details after the closing message", async () => {
    api.listChats.mockResolvedValue([{ ...existingChat, turns: [{ ...lastTurn, state: "failed" }] }]);
    api.snapshot.mockResolvedValue({ id: "run-1", state: "failed", nodes: [], capabilityConfigurations: {} });
    api.events.mockResolvedValue([
      { sequence: 1, event_type: "routing.started", payload: { sequence: 1 } },
      { sequence: 2, event_type: "workflow.failed", created_at: "2026-12-11T08:23:31Z", payload: { reason: "路由模型响应被截断。" } },
      { sequence: 3, event_type: "archmage.final", payload: { message: "首轮路由失败，尚未分派 Agent。" } },
    ]);

    render(<ChatHome {...props} />);
    fireEvent.click(await screen.findByRole("button", { name: /^导出脚本/ }));
    expect(await screen.findByText("首轮路由失败，尚未分派 Agent。")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "运行详情" }));
    expect(screen.getByText("路由模型响应被截断。").closest("[hidden]")).toBeNull();
    expect(screen.getByRole("time").getAttribute("datetime")).toBe("2026-12-11T08:23:31Z");
  });

  it.each([
    ["clarification", "clarify", "Archmage 的提问", "向用户提问"],
    ["answer", "answer", "Archmage 最终答复", "直接答复"],
    ["blocked", "blocked", "Archmage 的阻塞说明", "报告阻塞"],
  ])("shows the %s closing message and routing decision", async (kind, action, name, decisionLabel) => {
    api.events.mockResolvedValue([
      { sequence: 1, event_type: "routing.decided", payload: { sequence: 1, decision: { action, artifact_ids: [], reason: "交付检查" } } },
      { sequence: 2, event_type: "archmage.final", payload: { kind, message: "本轮的结论正文" } },
    ]);
    render(<ChatHome {...props} />);
    fireEvent.click(await screen.findByRole("button", { name: /^导出脚本/ }));
    expect(within(await screen.findByRole("region", { name })).getByText("本轮的结论正文")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "运行详情" }));
    const routing = screen.getByRole("region", { name: "交付与流转" });
    expect(within(routing).getByText(decisionLabel)).toBeTruthy();
    expect(within(routing).getByText("交付检查")).toBeTruthy();
  });

  it("keeps older Archmage reports under their author when the original result is unavailable", async () => {
    api.snapshot.mockResolvedValue({ state: "completed", nodes: [{ id: "node-1", key: "coder", state: "succeeded" }], capabilityConfigurations: {} });
    api.events.mockResolvedValue([
      { sequence: 1, event_type: "archmage.progress", node_id: "node-1", attempt_id: "attempt-1", payload: { message: "历史汇报" } },
    ]);
    render(<ChatHome {...props} />);
    fireEvent.click(await screen.findByRole("button", { name: /^导出脚本/ }));
    const report = await screen.findByRole("region", { name: "Archmage 汇报 · Coder" });
    expect(within(report).getByText("历史汇报")).toBeTruthy();
    expect(report.querySelector(".archmage-reply-mark")).not.toBeNull();
    expect(screen.queryByRole("region", { name: "Coder 的回复" })).toBeNull();
  });

  it("shows Capability and Run details inline without opening the historical workbench", async () => {
    api.snapshot.mockResolvedValue({
      id: "run-1", state: "completed", workspace: "/scripts", capabilityConfigurations: { coder: { icon: "compass" } },
      nodes: [{ id: "node-1", key: "coder", state: "succeeded" }],
    });
    api.events.mockResolvedValue([
      { sequence: 1, event_type: "agent.progress", node_id: "node-1", attempt_id: "attempt-1", payload: { kind: "message", label: "message", text: "开始修改" } },
      { sequence: 2, event_type: "node.succeeded", node_id: "node-1", attempt_id: "attempt-2", payload: { result_artifact_id: "result-2" } },
      { sequence: 3, event_type: "node.succeeded", node_id: "node-1", attempt_id: "attempt-1", payload: { result_artifact_id: "result-1" } },
      { sequence: 4, event_type: "archmage.progress", node_id: "node-1", attempt_id: "attempt-2", payload: { message: "导出逻辑已经修改，接下来验证生成的文件。" } },
      { sequence: 5, event_type: "routing.decided", payload: { triggerAttemptId: "attempt-2", decision: { action: "answer", artifact_ids: ["result-1"], reason: "导出结果已经验证" } } },
      { sequence: 6, event_type: "archmage.final", payload: { message: "已完成导出逻辑的修改，并验证了生成结果。" } },
    ]);
    api.attemptResults.mockResolvedValue([
      { nodeId: "node-1", attemptId: "attempt-1", resultArtifactId: "result-1", output: { summary_markdown: "第一次提交的原始摘要" } },
      { nodeId: "node-1", attemptId: "attempt-2", resultArtifactId: "result-2", output: { summary_markdown: "第二个 Attempt 先提交了结果" }, fileChanges: [{ path: "export.py", change: "modified" }] },
    ]);
    render(<ChatHome {...props} />);
    fireEvent.click(await screen.findByRole("button", { name: /^导出脚本/ }));
    const replies = await screen.findAllByRole("region", { name: "Coder 的回复" });
    expect(replies).toHaveLength(2);
    expect(within(screen.getByRole("region", { name: "Archmage 最终答复" })).getByText("已完成导出逻辑的修改，并验证了生成结果。")).toBeTruthy();
    expect(replies[0].querySelector(".capability-avatar .lucide-compass")).not.toBeNull();
    expect(within(replies[0]).getByText("第二个 Attempt 先提交了结果")).toBeTruthy();
    expect(screen.queryByText("导出逻辑已经修改，接下来验证生成的文件。")).toBeNull();
    expect(within(replies[0]).queryByText("export.py")).toBeNull();
    const details = within(replies[0]).getByRole("button", { name: "查看执行详情" });
    fireEvent.click(details);
    expect(details.getAttribute("aria-expanded")).toBe("true");
    expect(within(replies[0]).getByText("导出逻辑已经修改，接下来验证生成的文件。")).toBeTruthy();
    expect(within(replies[0]).getByText("导出结果已经验证")).toBeTruthy();
    expect(within(replies[0]).getByText(/summary_markdown/)).toBeTruthy();
    expect(within(replies[0]).getByText("export.py")).toBeTruthy();
    expect(within(replies[1]).getByText("第一次提交的原始摘要")).toBeTruthy();
    fireEvent.click(within(replies[1]).getByRole("button", { name: "查看执行详情" }));
    expect(within(replies[1]).getByText("开始修改")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "运行详情" }));
    expect(screen.queryByRole("button", { name: "打开工作区" })).toBeNull();
    expect(screen.queryByText("运行工作区")).toBeNull();
    expect(screen.getByRole("region", { name: "交付与流转" })).toBeTruthy();
    expect(props.onOpenRun).not.toHaveBeenCalled();
    fireEvent.click(within(replies[0]).getByRole("button", { name: "收起执行详情" }));
    expect(within(replies[0]).queryByText("export.py")).toBeNull();
  });
});
