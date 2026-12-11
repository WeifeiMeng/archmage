// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AgentManagement } from "./AgentManagement";
import type { AgentInstallGuidance, AgentInstance, AgentManagementSnapshot, AgentOnboardingProgress } from "./model";

type ProgressListener = (event: { payload: AgentOnboardingProgress }) => void;
const { invoke, listen } = vi.hoisted(() => ({
  invoke: vi.fn(),
  listen: vi.fn<(name: string, callback: ProgressListener) => Promise<() => void>>(async () => () => undefined),
}));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen }));

function listenForProgress() {
  let listener: ProgressListener | undefined;
  listen.mockImplementation(async (_name, callback) => {
    listener = callback;
    return () => undefined;
  });
  return (payload: AgentOnboardingProgress) => listener?.({ payload });
}

const providers = ["codex", "deepseek_harness", "qoder"] as const;
const snapshot: AgentManagementSnapshot = { adapters: [], instances: [], bindings: [] };
const guidance: AgentInstallGuidance[] = providers.map((providerKind) => ({
  providerKind, platform: "macos", architecture: "aarch64", supported: true, detected: false,
  prerequisite: null, command: null, documentationUrl: "https://example.com", unsupportedReason: null,
}));
const installed: AgentInstance = {
  id: "qoder-local", providerKind: "qoder", displayName: "Qoder CLI",
  executablePath: "/bin/qoder", providerRoute: null, model: null,
  agentName: null, providerConfig: {}, enabled: true, connectionState: "failed",
  discoveredVersion: "1.0", lastVerifiedAt: null, lastError: "需要认证", verificationThreadId: null,
  detectedPath: "/opt/qoder/bin/qoder", installationSource: "local",
};

function providerHeading(name: string) {
  return within(screen.getByRole("heading", { name }).closest("section")!);
}

afterEach(() => {
  cleanup();
  invoke.mockReset();
  listen.mockReset();
  listen.mockResolvedValue(() => undefined);
});

describe("Agent onboarding", () => {
  it("reports backend install stages and cancels the requested provider", async () => {
    const publish = listenForProgress();
    let finishInstall!: (result: AgentManagementSnapshot) => void;
    const install = new Promise<AgentManagementSnapshot>((resolve) => { finishInstall = resolve; });
    invoke.mockImplementation(async (command: string, args?: { install?: boolean }) => {
      if (command === "list_agent_install_guidance") return guidance;
      if (command === "onboard_agent" && args?.install) return install;
      if (command === "cancel_agent_onboarding") finishInstall(snapshot);
      return snapshot;
    });
    render(<AgentManagement onError={vi.fn()} onOpenCapabilities={vi.fn()} />);

    await screen.findByRole("heading", { name: "Qoder" });
    const qoder = providerHeading("Qoder");
    fireEvent.click(await qoder.findByRole("button", { name: "一键安装" }));
    expect(qoder.getByRole("status").textContent).toContain("正在安装");
    expect(providerHeading("Codex").queryByRole("status")).toBeNull();
    fireEvent.click(qoder.getByRole("button", { name: "取消安装" }));
    expect(invoke).toHaveBeenCalledWith("cancel_agent_onboarding", { providerKind: "qoder" });
    act(() => publish({ providerKind: "qoder", stage: "verifying" }));
    expect(qoder.getByRole("status").textContent).toContain("正在验证");
    expect(qoder.queryByRole("button", { name: "取消安装" })).toBeNull();
    await qoder.findByRole("button", { name: "一键安装" });
  });

  it("automatically checks all providers and installs a missing one on request", async () => {
    const methods: Record<string, unknown> = {
      get_agent_management: snapshot, list_agent_install_guidance: guidance,
      onboard_agent: snapshot,
    };
    invoke.mockImplementation(async (command: string) => methods[command]);
    render(<AgentManagement onError={vi.fn()} onOpenCapabilities={vi.fn()} />);

    await waitFor(() => providers.forEach((providerKind) =>
      expect(invoke).toHaveBeenCalledWith("onboard_agent", { providerKind, install: false, force: false })));
    const install = await providerHeading("Qoder").findByRole("button", { name: "一键安装" });
    fireEvent.click(install);
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("onboard_agent", { providerKind: "qoder", install: true, force: false }));
  });

  it("keeps manual guidance for a platform without one-click install", async () => {
    invoke.mockImplementation(async (command: string) => {
      if (command === "list_agent_install_guidance") {
        return guidance.map((item) => item.providerKind === "qoder" ? { ...item, automaticInstall: false } : item);
      }
      return snapshot;
    });
    render(<AgentManagement onError={vi.fn()} onOpenCapabilities={vi.fn()} />);

    await screen.findByRole("heading", { name: "Qoder" });
    const qoder = providerHeading("Qoder");
    await qoder.findByText("当前平台未提供一键安装。");
    expect(qoder.queryByRole("button", { name: "一键安装" })).toBeNull();
    expect(qoder.getByRole("button", { name: "安装指引" })).toBeTruthy();
  });

  it("keeps out-of-order provider responses and submits a credential for automatic verification", async () => {
    const dsh = { ...installed, id: "dsh-local", providerKind: "deepseek_harness" as const, displayName: "DSH SDK" };
    let finishQoder!: (result: AgentManagementSnapshot) => void;
    const qoderResult = new Promise<AgentManagementSnapshot>((resolve) => { finishQoder = resolve; });
    invoke.mockImplementation(async (command: string, args?: { providerKind?: string }) => {
      if (command === "get_agent_management") return snapshot;
      if (command === "list_agent_install_guidance") return guidance;
      if (command === "authenticate_agent") {
        return { ...snapshot, instances: [{ ...installed, connectionState: "ready", lastError: null }] };
      }
      if (args?.providerKind === "qoder") return qoderResult;
      if (args?.providerKind === "deepseek_harness") return { ...snapshot, instances: [dsh] };
      return snapshot;
    });
    render(<AgentManagement onError={vi.fn()} onOpenCapabilities={vi.fn()} />);

    await screen.findByRole("heading", { name: "DSH SDK" });
    await act(async () => { finishQoder({ ...snapshot, instances: [installed] }); });
    const qoder = providerHeading("Qoder");
    expect(qoder.getByText("/opt/qoder/bin/qoder")).toBeTruthy();
    expect(qoder.getByText("本机安装")).toBeTruthy();
    const auth = await qoder.findByRole("button", { name: "配置认证" });
    fireEvent.click(auth);
    fireEvent.change(qoder.getByLabelText("Qoder Personal Access Token"), { target: { value: "example-token" } });
    fireEvent.click(qoder.getByRole("button", { name: "保存并验证" }));
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("authenticate_agent", { agentInstanceId: "qoder-local", credential: "example-token" }));
    await qoder.findByText("可用");
    expect(screen.getByRole("heading", { name: "DSH SDK" })).toBeTruthy();
  });
});
