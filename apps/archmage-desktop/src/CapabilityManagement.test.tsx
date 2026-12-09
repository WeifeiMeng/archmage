// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { CapabilityManagement } from "./CapabilityManagement";
import type { CapabilityConfiguration, CapabilityConfigurationInput } from "./model";

const { createCapability, getConfiguration, saveConfiguration } = vi.hoisted(() => ({
  createCapability: vi.fn(),
  getConfiguration: vi.fn(),
  saveConfiguration: vi.fn(),
}));

vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ confirm: vi.fn() }));
vi.mock("./api", () => ({
  api: { createCapability, getCapabilityManagement: getConfiguration, saveCapabilityConfiguration: saveConfiguration },
}));

afterEach(cleanup);

it("selects, saves and resets a Capability icon through the existing editor", async () => {
  const configuration: CapabilityConfiguration = {
    key: "designer", displayName: "Designer", description: "设计方案",
    extraInstructions: "", skills: [], tools: [], agentInstanceId: "codex-default",
    revision: 0, promptVersion: "v1",
  };
  const instances = [{
    id: "codex-default", providerKind: "codex", enabled: true,
    displayName: "Codex", connectionState: "ready",
  }];
  getConfiguration.mockResolvedValue({ instances, configurations: [configuration], edges: [] });
  saveConfiguration.mockImplementation(async (input: CapabilityConfigurationInput) => ({
    instances, configurations: [{ ...configuration, ...input, revision: input.revision + 1 }], edges: [],
  }));
  const onDirtyChange = vi.fn();
  render(<CapabilityManagement onError={vi.fn()} onDirtyChange={onDirtyChange} />);

  const defaultIcon = await screen.findByRole<HTMLInputElement>("radio", { name: "角色默认" });
  const compass = screen.getByRole<HTMLInputElement>("radio", { name: "指南针" });
  const saveButton = screen.getByRole<HTMLButtonElement>("button", { name: "保存能力" });
  expect(defaultIcon.checked).toBe(true);
  expect(saveButton.disabled).toBe(true);
  fireEvent.click(compass);
  expect(compass.checked).toBe(true);
  expect(onDirtyChange).toHaveBeenLastCalledWith(true);
  fireEvent.click(saveButton);
  await screen.findByText("能力配置已保存，仅影响之后创建的 Run。");
  expect(saveConfiguration).toHaveBeenLastCalledWith(expect.objectContaining({ icon: "compass", revision: 0 }));
  expect(compass.checked).toBe(true);
  expect(saveButton.disabled).toBe(true);

  fireEvent.click(defaultIcon);
  fireEvent.click(saveButton);
  await screen.findByText("能力配置已保存，仅影响之后创建的 Run。");
  expect(saveConfiguration).toHaveBeenLastCalledWith(expect.objectContaining({ icon: "default", revision: 1 }));
});

it("creates and selects a blank capability and saves subsequent permission changes", async () => {
  const key = "custom-dd410795-5001-46c8-a59c-93014467e77e";
  const configuration = {
    key, displayName: "文档维护", description: "核对并更新使用文档",
    agentInstanceId: "codex-default", workspaceAccess: "read_only", icon: "file",
    extraInstructions: "", skills: [], tools: [], revision: 0, promptVersion: "v1",
  };
  const instances = [
    { id: "codex-default", providerKind: "codex", enabled: true, displayName: "Codex", connectionState: "ready" },
    { id: "disabled-codex", providerKind: "codex", enabled: false, displayName: "Disabled", connectionState: "ready" },
  ];
  getConfiguration.mockResolvedValue({ instances, configurations: [], edges: [] });
  createCapability.mockResolvedValue(configuration);
  saveConfiguration.mockResolvedValue({
    instances, configurations: [{ ...configuration, workspaceAccess: "workspace_write", revision: 1 }], edges: [],
  });
  render(<CapabilityManagement onError={vi.fn()} onDirtyChange={vi.fn()} />);

  const trigger = await screen.findByRole("button", { name: "新建能力" });
  fireEvent.click(trigger);
  const dialog = within(screen.getByRole("dialog", { name: "新建能力" }));
  const name = dialog.getByRole<HTMLInputElement>("textbox", { name: "能力名称" });
  const description = dialog.getByRole<HTMLTextAreaElement>("textbox", { name: "职责描述" });
  const agent = dialog.getByRole<HTMLSelectElement>("combobox", { name: "执行 Agent" });
  expect(document.activeElement).toBe(name);
  expect(name.value).toBe("");
  expect(description.value).toBe("");
  expect(agent.value).toBe("");
  expect(dialog.queryByRole("option", { name: "Disabled" })).toBeNull();
  expect(dialog.getByRole<HTMLSelectElement>("combobox", { name: "工作区权限" }).value).toBe("read_only");
  expect(dialog.getByRole<HTMLButtonElement>("button", { name: "创建能力" }).disabled).toBe(true);

  fireEvent.change(name, { target: { value: " 文档维护 " } });
  fireEvent.change(description, { target: { value: "核对并更新使用文档" } });
  fireEvent.change(agent, { target: { value: "codex-default" } });
  fireEvent.click(dialog.getByRole("radio", { name: "文档" }));
  fireEvent.click(dialog.getByRole("button", { name: "创建能力" }));
  expect(await screen.findByRole("heading", { name: "文档维护" })).toBeTruthy();
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(document.activeElement).toBe(trigger);
  expect(createCapability).toHaveBeenLastCalledWith({
    displayName: "文档维护", description: "核对并更新使用文档",
    icon: "file", agentInstanceId: "codex-default", workspaceAccess: "read_only",
  });
  const access = screen.getByRole<HTMLSelectElement>("combobox", { name: "工作区权限" });
  expect(access.value).toBe("read_only");
  fireEvent.change(access, { target: { value: "workspace_write" } });
  fireEvent.click(screen.getByRole("button", { name: "保存能力" }));
  await waitFor(() => expect(saveConfiguration).toHaveBeenLastCalledWith(
    expect.objectContaining({ key, revision: 0, workspaceAccess: "workspace_write" }),
  ));
  await screen.findByText("能力配置已保存，仅影响之后创建的 Run。");
});
