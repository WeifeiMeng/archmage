import { useEffect, useId, useRef, useState, type FormEvent, type RefObject } from "react";
import { LoaderCircle } from "lucide-react";
import { api } from "./api";
import { CapabilityAgentOptions, CapabilityIconField, CapabilityWorkspaceField } from "./CapabilityFields";
import type { AgentInstance, CapabilityConfiguration, CreateCapabilityInput } from "./model";

export function CapabilityCreateDialog({ instances, trigger, onCreated, onDismiss }: {
  instances: AgentInstance[];
  trigger: RefObject<HTMLButtonElement | null>;
  onCreated: (configuration: CapabilityConfiguration) => void;
  onDismiss: () => void;
}) {
  const headingId = useId();
  const dialogRef = useRef<HTMLDialogElement>(null);
  const nameRef = useRef<HTMLInputElement>(null);
  const pending = useRef(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [draft, setDraft] = useState<CreateCapabilityInput>({
    displayName: "", description: "", icon: "default", agentInstanceId: "", workspaceAccess: "read_only",
  });
  const canCreate = !!draft.displayName.trim() && !!draft.description.trim()
    && instances.some((instance) => instance.id === draft.agentInstanceId);

  useEffect(() => {
    const dialog = dialogRef.current;
    if (!dialog) return;
    if (typeof dialog.showModal === "function") dialog.showModal();
    else dialog.setAttribute("open", "");
    nameRef.current?.focus();
    return () => {
      if (dialog.open && typeof dialog.close === "function") dialog.close();
      else dialog.removeAttribute("open");
      trigger.current?.focus();
    };
  }, [trigger]);

  async function create(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (pending.current || !canCreate) return;
    pending.current = true;
    setError(null);
    setBusy(true);
    try {
      const created = await api.createCapability({
        ...draft, displayName: draft.displayName.trim(), description: draft.description.trim(),
      });
      onCreated(created);
    } catch (reason) {
      setError(`创建能力失败：${String(reason)}`);
    } finally {
      setBusy(false);
      pending.current = false;
    }
  }

  return <dialog ref={dialogRef} className="cap-create-dialog" aria-labelledby={headingId} onCancel={(event) => {
    event.preventDefault();
    if (!pending.current) onDismiss();
  }}>
    <form aria-busy={busy} onSubmit={create}>
      <h2 id={headingId}>新建能力</h2>
      <label className="cap-form-field">
        <span>能力名称</span>
        <input ref={nameRef} required maxLength={80} disabled={busy} value={draft.displayName}
          onChange={(event) => setDraft({ ...draft, displayName: event.target.value })} />
      </label>
      <label className="cap-form-field">
        <span>职责描述</span>
        <textarea required rows={3} maxLength={500} disabled={busy} value={draft.description}
          onChange={(event) => setDraft({ ...draft, description: event.target.value })} />
      </label>
      <div className="cap-form-pair">
        <label className="cap-form-field">
          <span>执行 Agent</span>
          <select required disabled={busy || instances.length === 0} value={draft.agentInstanceId}
            onChange={(event) => setDraft({ ...draft, agentInstanceId: event.target.value })}>
            <option value="" disabled>{instances.length ? "选择 Agent" : "无可用 Agent"}</option>
            <CapabilityAgentOptions instances={instances} />
          </select>
        </label>
        <CapabilityWorkspaceField value={draft.workspaceAccess} disabled={busy}
          onChange={(workspaceAccess) => setDraft({ ...draft, workspaceAccess })} />
      </div>
      {instances.length === 0 && <p className="cap-field-help">请先在 Agent 管理中添加或启用实例。</p>}
      <CapabilityIconField value={draft.icon} disabled={busy} onChange={(icon) => setDraft({ ...draft, icon })} />
      {error && <p className="cap-create-error" role="alert">{error}</p>}
      <footer className="cap-create-actions">
        <button type="button" disabled={busy} onClick={onDismiss}>取消</button>
        <button type="submit" className="cap-primary-button" disabled={busy || !canCreate}>
          {busy && <LoaderCircle className="spin" size={15} />}创建能力
        </button>
      </footer>
    </form>
  </dialog>;
}
