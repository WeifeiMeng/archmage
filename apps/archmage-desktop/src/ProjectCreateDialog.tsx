import { FolderOpen, LoaderCircle } from "lucide-react";
import { open } from "@tauri-apps/plugin-dialog";
import { useEffect, useId, useRef, useState } from "react";
import { api } from "./api";
import { folderDisplayName, type Project } from "./chatModel";

export function ProjectCreateDialog({ onCreated, onDismiss }: {
  onCreated: (project: Project) => void;
  onDismiss: () => void;
}) {
  const headingId = useId();
  const dialogRef = useRef<HTMLDialogElement>(null);
  const nameRef = useRef<HTMLInputElement>(null);
  const pending = useRef(false);
  const [name, setName] = useState("");
  const [folder, setFolder] = useState("");
  const [busy, setBusy] = useState<"folder" | "create" | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    const dialog = dialogRef.current;
    if (!dialog) return;
    if (typeof dialog.showModal === "function") dialog.showModal();
    else dialog.setAttribute("open", "");
    nameRef.current?.focus();
    return () => {
      if (dialog.open && typeof dialog.close === "function") dialog.close();
    };
  }, []);

  async function chooseFolder() {
    if (pending.current) return;
    pending.current = true;
    setBusy("folder");
    setError(null);
    try {
      const chosen = await open({ directory: true, multiple: false, title: "选择项目文件夹" });
      if (typeof chosen !== "string") return;
      setFolder(chosen);
      setName((current) => current.trim() ? current : folderDisplayName(chosen));
    } catch (reason) {
      setError(String(reason));
    } finally {
      pending.current = false;
      setBusy(null);
    }
  }

  async function createProject() {
    if (pending.current || !folder || !name.trim()) return;
    pending.current = true;
    setBusy("create");
    setError(null);
    try {
      onCreated(await api.createProject(name.trim(), folder));
    } catch (reason) {
      setError(String(reason));
    } finally {
      pending.current = false;
      setBusy(null);
    }
  }

  return <dialog ref={dialogRef} className="chat-project-dialog" aria-labelledby={headingId} onCancel={(event) => {
    event.preventDefault();
    if (!pending.current) onDismiss();
  }}>
    <form onSubmit={(event) => { event.preventDefault(); void createProject(); }}>
      <h2 id={headingId}>新建项目</h2>
      <label className="chat-project-field">
        <span>项目名称</span>
        <input ref={nameRef} value={name} maxLength={80} disabled={busy === "create"}
          placeholder="例如：脚本工具" onChange={(event) => setName(event.target.value)} />
      </label>
      <div className="chat-project-field">
        <span>项目文件夹</span>
        <button type="button" className="chat-project-picker" aria-label="选择项目文件夹"
          title={folder || undefined} disabled={busy !== null} onClick={() => void chooseFolder()}>
          {busy === "folder" ? <LoaderCircle className="spin" size={16} /> : <FolderOpen size={16} />}
          <span>{folder || "选择本地文件夹"}</span>
        </button>
        <small>项目中的新对话会使用此文件夹。</small>
      </div>
      {error && <p className="chat-project-error" role="alert">{error}</p>}
      <div className="chat-project-dialog-actions">
        <button type="button" className="chat-action" disabled={busy !== null} onClick={onDismiss}>取消</button>
        <button type="submit" className="chat-project-primary" disabled={busy !== null || !folder || !name.trim()}>
          {busy === "create" && <LoaderCircle className="spin" size={15} />}
          创建项目
        </button>
      </div>
    </form>
  </dialog>;
}
