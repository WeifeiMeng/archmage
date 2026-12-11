import { isTauri } from "@tauri-apps/api/core";
import { CheckCircle2, Circle, Clock3 } from "lucide-react";
import { useEffect, useState } from "react";
import { api } from "./api";
import { ManagementHero } from "./ManagementHero";
import type { ArchmageLlmInput, ArchmageLlmView } from "./model";
import "./settings.css";

const defaults = { endpoint: "https://api.deepseek.com", model: "deepseek-flash", hasApiKey: false };
type Feedback = { status: "success" | "error"; message: string };

export function ArchmageLlmSettings() {
  const [saved, setSaved] = useState<ArchmageLlmView>(defaults);
  const [testPassed, setTestPassed] = useState(false);
  const [endpoint, setEndpoint] = useState(defaults.endpoint);
  const [model, setModel] = useState(defaults.model);
  const [apiKey, setApiKey] = useState("");
  const [loadAttempt, setLoadAttempt] = useState(0);
  const [loadState, setLoadState] = useState<"loading" | "ready" | "failed">("loading");
  const [pending, setPending] = useState<"test" | "save" | null>(null);
  const [feedback, setFeedback] = useState<Feedback | null>(null);

  useEffect(() => {
    if (!isTauri()) return;
    let active = true;
    api.archmageLlmGet().then((configuration) => {
      if (!active) return;
      const current = configuration ?? defaults;
      setSaved(current);
      setTestPassed(false);
      setEndpoint(current.endpoint);
      setModel(current.model);
      setLoadState("ready");
    }).catch((reason) => {
      if (!active) return;
      setLoadState("failed");
      setFeedback({ status: "error", message: `读取设置失败：${String(reason)}` });
    });
    return () => { active = false; };
  }, [loadAttempt]);

  const key = apiKey.trim();
  const input: ArchmageLlmInput = { endpoint: endpoint.trim(), model: model.trim(), ...(key ? { apiKey: key } : {}) };
  const canSubmit = Boolean(input.endpoint && input.model && (saved.hasApiKey || key));
  const dirty = input.endpoint !== saved.endpoint || input.model !== saved.model || Boolean(key);

  const verifiedAt = saved.hasApiKey ? saved.verifiedAt : null;
  const statusText = testPassed ? "连接测试通过，待保存" : dirty ? "当前修改尚未验证"
    : verifiedAt ? "连接已验证"
    : saved.hasApiKey ? "已保存，尚未验证" : saved !== defaults ? "API Key 不可用" : "尚未配置";
  const StatusIcon = testPassed || verifiedAt && !dirty ? CheckCircle2 : saved.hasApiKey || dirty ? Clock3 : Circle;

  function resetTest() {
    setTestPassed(false);
    setFeedback(null);
  }

  async function submit(action: "test" | "save") {
    if (!canSubmit || pending || (action === "save" && !testPassed)) return;
    setFeedback(null);
    setPending(action);
    try {
      if (action === "test") {
        setTestPassed(false);
        await api.archmageLlmTest(input);
        setTestPassed(true);
      } else {
        const configuration = await api.archmageLlmSave(input);
        setSaved(configuration);
        setEndpoint(configuration.endpoint);
        setModel(configuration.model);
        setApiKey("");
        setTestPassed(false);
        setFeedback({ status: "success", message: "接入点已保存。" });
      }
    } catch (reason) {
      const error = key ? String(reason).replaceAll(key, "••••") : String(reason);
      setFeedback({ status: "error", message: `${action === "test" ? "连接测试失败" : "保存设置失败"}：${error}` });
    } finally {
      setPending(null);
    }
  }

  return <section className="settings-view">
    <ManagementHero eyebrow="ARCHMAGE LLM" title="大模型接入点" description="Archmage 用这个模型分配任务并在对话中汇报进展。任务文本、成员职责和相关交付摘要会发送到配置的服务。" />
    {!isTauri() ? <p className="settings-llm-feedback">请在 Archmage 桌面应用中配置大模型接入点。</p>
      : loadState === "loading" ? <p className="settings-llm-feedback" role="status">正在读取接入点设置…</p>
      : loadState === "failed" ? <div className="settings-llm-feedback">
        <p role="alert">{feedback?.message}</p>
        <button type="button" onClick={() => { setFeedback(null); setLoadState("loading"); setLoadAttempt((value) => value + 1); }}>重新读取</button>
      </div>
      : <form className="settings-llm-form" onSubmit={(event) => { event.preventDefault(); void submit("save"); }}>
        <div className="settings-llm-status" role="status">
          <span className={testPassed || verifiedAt && !dirty ? "verified" : undefined}><StatusIcon size={16} aria-hidden="true" />{statusText}</span>
          {verifiedAt && !dirty && !testPassed && <time dateTime={new Date(verifiedAt * 1000).toISOString()}>
            上次验证 {new Date(verifiedAt * 1000).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" })}
          </time>}
        </div>
        <fieldset disabled={pending !== null}>
          <label>服务地址<input type="url" value={endpoint} required spellCheck={false}
            onChange={(event) => { setEndpoint(event.target.value); resetTest(); }} /></label>
          <label>模型名称<input value={model} required spellCheck={false}
            onChange={(event) => { setModel(event.target.value); resetTest(); }} /></label>
          <label>API Key<input type="password" value={apiKey} required={!saved.hasApiKey} autoComplete="new-password" aria-describedby="archmage-llm-key-help"
            onChange={(event) => { setApiKey(event.target.value); resetTest(); }} /></label>
          <small id="archmage-llm-key-help">{saved.hasApiKey ? "留空会沿用 Archmage 已保存的 API Key。"
            : saved !== defaults ? "请重新输入 API Key，测试连接后保存到 Archmage。"
            : "API Key 保存在 Archmage 的本地应用数据目录中。"}</small>
        </fieldset>
        <div className="settings-llm-actions">
          <button type="button" disabled={Boolean(pending) || !canSubmit} onClick={() => void submit("test")}>
            {pending === "test" ? "正在测试…" : "测试连接"}
          </button>
          <button type="submit" disabled={Boolean(pending) || !canSubmit || !testPassed}>
            {pending === "save" ? "正在保存…" : "保存设置"}
          </button>
        </div>
        {feedback && <p role={feedback.status === "error" ? "alert" : "status"} className={`settings-llm-feedback ${feedback.status}`}>{feedback.message}</p>}
      </form>}
  </section>;
}
