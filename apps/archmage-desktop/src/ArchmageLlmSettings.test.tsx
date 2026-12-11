// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { api } from "./api";
import { ArchmageLlmSettings } from "./ArchmageLlmSettings";

vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke: vi.fn() }));

afterEach(() => { cleanup(); vi.restoreAllMocks(); });

describe("Archmage LLM settings", () => {
  it("keeps the previous endpoint and model when the API key must be re-entered", async () => {
    const current = { endpoint: "https://api.deepseek.com/v1/", model: "deepseek-flash", hasApiKey: false, verifiedAt: 1796515200 };
    vi.spyOn(api, "archmageLlmGet").mockResolvedValue(current);
    render(<ArchmageLlmSettings />);
    expect(await screen.findByText(/请重新输入 API Key/)).toBeTruthy();
    expect(screen.getByLabelText<HTMLInputElement>("服务地址").value).toBe(current.endpoint);
    expect(screen.getByLabelText<HTMLInputElement>("模型名称").value).toBe(current.model);
    expect(screen.getByRole<HTMLButtonElement>("button", { name: "测试连接" }).disabled).toBe(true);
    expect(screen.queryByText("连接已验证")).toBeNull();
  });

  it("tests draft model settings, preserves the stored key, and clears a replacement key after saving", async () => {
    const current = { endpoint: "https://api.deepseek.com", model: "deepseek-flash", hasApiKey: true };
    vi.spyOn(api, "archmageLlmGet").mockResolvedValue(current);
    const test = vi.spyOn(api, "archmageLlmTest").mockResolvedValue();
    const save = vi.spyOn(api, "archmageLlmSave").mockResolvedValue({ ...current, model: "deepseek-v4-pro", verifiedAt: 1796515200 });

    const view = render(<ArchmageLlmSettings />);
    const model = await screen.findByLabelText("模型名称");
    const apiKey = screen.getByLabelText<HTMLInputElement>("API Key");
    expect(apiKey.value).toBe("");
    fireEvent.change(model, { target: { value: "deepseek-v4-pro" } });
    fireEvent.click(screen.getByRole("button", { name: "测试连接" }));
    await screen.findByText("连接测试通过，待保存");
    expect(test).toHaveBeenCalledWith({ endpoint: current.endpoint, model: "deepseek-v4-pro" });
    expect(save).not.toHaveBeenCalled();

    fireEvent.change(apiKey, { target: { value: "replacement" } });
    const saveButton = screen.getByRole<HTMLButtonElement>("button", { name: "保存设置" });
    expect(saveButton.disabled).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: "测试连接" }));
    await screen.findByText("连接测试通过，待保存");
    fireEvent.click(saveButton);
    await waitFor(() => expect(save).toHaveBeenCalledWith({ endpoint: current.endpoint, model: "deepseek-v4-pro", apiKey: "replacement" }));
    await screen.findByText("接入点已保存。");
    expect(screen.getByText("连接已验证")).toBeTruthy();
    expect(screen.getByText(/上次验证/)).toBeTruthy();
    expect(apiKey.value).toBe("");

    view.unmount();
    vi.mocked(api.archmageLlmGet).mockResolvedValue({ ...current, model: "deepseek-v4-pro", verifiedAt: 1796515200 });
    render(<ArchmageLlmSettings />);
    await screen.findByText("连接已验证");
    expect(screen.getByText(/上次验证/)).toBeTruthy();
  });
});
