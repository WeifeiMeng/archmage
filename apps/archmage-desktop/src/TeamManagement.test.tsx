// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { api } from "./api";
import { TeamManagement } from "./TeamManagement";
import type { Team } from "./model";

vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke: vi.fn() }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ confirm: vi.fn().mockResolvedValue(true) }));

afterEach(() => { cleanup(); vi.restoreAllMocks(); });

const flow = {
  id: "team-1", name: "工程", revision: 3,
  graph: {
    mode: "flow" as const, entry: "coder" as const, terminal: "reviewer" as const,
    nodes: [{ capability: "coder" as const, x: 200, y: 120 }, { capability: "reviewer" as const, x: 500, y: 120 }],
    edges: [{ from: "coder" as const, to: "reviewer" as const }],
  },
};

const customKey = "custom-dd410795-5001-46c8-a59c-93014467e77e";

function setup(teams: Team[] = [flow]) {
  vi.spyOn(api, "listTeams").mockResolvedValue(teams);
  vi.spyOn(api, "getCapabilityManagement").mockResolvedValue({
    configurations: [{
      key: "coder", displayName: "产品工程师", description: "实现产品需求",
      agentInstanceId: "codex-1", extraInstructions: "", skills: [], tools: [], revision: 1, promptVersion: "",
    }, {
      key: customKey, displayName: "文档维护", description: "核对并更新使用文档",
      agentInstanceId: "codex-1", extraInstructions: "", skills: [], tools: [], revision: 0, promptVersion: "",
      workspaceAccess: "read_only",
    }],
    instances: [{
      id: "codex-1", displayName: "本地 Codex", providerKind: "codex", enabled: true,
      executablePath: null, providerRoute: null, model: null, agentName: null, providerConfig: {},
      connectionState: "ready", discoveredVersion: null, lastVerifiedAt: null, lastError: null, verificationThreadId: null,
    }],
    edges: [],
  });
  return render(<TeamManagement onError={vi.fn()} onDirtyChange={vi.fn()} />);
}

describe("Team member editor", () => {
  it("keeps the fixed flow until explicitly converted and uses the current team revision", async () => {
    setup();
    const save = vi.spyOn(api, "saveTeam").mockImplementation(async (_id, revision, name, graph) => ({ id: flow.id, revision: revision + 1, name, graph }));
    expect(await screen.findByText("实现产品需求")).toBeTruthy();
    expect(screen.getByText("本地 Codex")).toBeTruthy();
    expect(screen.getByText("固定消息流设置")).toBeTruthy();
    expect(screen.queryByText("消息流画布")).toBeNull();
    expect(save).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: "转换为动态路由" }));
    await waitFor(() => expect(screen.queryByText("固定消息流设置")).toBeNull());
    fireEvent.click(screen.getByRole("button", { name: "保存团队" }));

    await waitFor(() => expect(save).toHaveBeenCalledWith(flow.id, 3, flow.name, {
      mode: "routed",
      nodes: [{ capability: "coder", x: 0, y: 0 }, { capability: "reviewer", x: 0, y: 0 }],
      edges: [], entry: null, terminal: null,
    }));
  });

  it("creates a dynamic team with a single member", async () => {
    setup([]);
    const create = vi.spyOn(api, "createTeam").mockImplementation(async (name, graph) => ({ id: "new", revision: 1, name, graph }));
    await screen.findByText("还没有团队。");
    fireEvent.click(screen.getByRole("button", { name: "创建团队" }));
    fireEvent.click(await screen.findByRole("checkbox", { name: /产品工程师/ }));
    fireEvent.click(screen.getByRole("button", { name: "保存团队" }));
    await waitFor(() => expect(create).toHaveBeenCalledWith("新团队", {
      mode: "routed", nodes: [{ capability: "coder", x: 0, y: 0 }], edges: [], entry: null, terminal: null,
    }));
  });

  it("shows custom capabilities after conversion and saves them with their stable keys", async () => {
    setup();
    const save = vi.spyOn(api, "saveTeam").mockImplementation(async (id, revision, name, graph) => ({ id, revision: revision + 1, name, graph }));
    await screen.findByRole("checkbox", { name: "产品工程师" });
    expect(screen.queryByRole("checkbox", { name: "文档维护" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "转换为动态路由" }));
    fireEvent.click(await screen.findByRole("checkbox", { name: "文档维护" }));
    fireEvent.click(screen.getByRole("button", { name: "保存团队" }));
    await waitFor(() => expect(save).toHaveBeenCalledWith(flow.id, 3, flow.name, {
      mode: "routed",
      nodes: [{ capability: "coder", x: 0, y: 0 }, { capability: "reviewer", x: 0, y: 0 }, { capability: customKey, x: 0, y: 0 }],
      edges: [], entry: null, terminal: null,
    }));
  });
});
