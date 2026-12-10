import type { AttemptResult, WorkspaceKind } from "./chatModel";

export const outcomeLabels: Record<string, string> = {
  completed: "已完成", implemented: "已实现", passed: "通过", failed: "未通过", blocked: "已阻塞",
  approved: "已批准", changes_requested: "需要修改",
};

export function ResultDetails({ result, workspaceKind }: { result: AttemptResult; workspaceKind: WorkspaceKind }) {
  const output = result.output;
  const status = typeof output.status === "string" ? outcomeLabels[output.status] : undefined;
  const commands = recordList(output.commands);
  const issues = recordList(output.issues);
  const paths = stringList(output.changed_paths);
  return <>
    {status && <p><strong>结果</strong> · {status}</p>}
    {typeof output.details_markdown === "string" && output.details_markdown.trim() && <section><h4>交付详情</h4><p>{output.details_markdown}</p></section>}
    {typeof output.design_markdown === "string" && <section><h4>设计方案</h4><p>{output.design_markdown}</p></section>}
    {[
      ["验收条件", output.acceptance_criteria], ["实施步骤", output.implementation_steps],
      ["说明", output.notes], ["测试限制", output.limitations],
    ].map(([title, value]) => {
      const entries = stringList(value);
      return entries.length > 0 && <section key={String(title)}>
        <h4>{String(title)}</h4><ul>{entries.map((entry, index) => <li key={index}>{entry}</li>)}</ul>
      </section>;
    })}
    {commands.length > 0 && <section><h4>测试检查</h4><ul>{commands.map((command, index) => <li key={index}>
      <code>{String(command.command)}</code> · {outcomeLabels[String(command.status)] ?? String(command.status)}
      {typeof command.summary === "string" && <p>{command.summary}</p>}
    </li>)}</ul></section>}
    {issues.length > 0 && <section><h4>审阅意见</h4><ul>{issues.map((issue, index) => <li key={index}>
      <strong>{String(issue.severity)}</strong> · <code>{String(issue.path)}</code>
      {typeof issue.message === "string" && <p>{issue.message}</p>}
    </li>)}</ul></section>}
    {result.fileChanges ? <section className="chat-file-changes">
      <h4>文件改动 · {result.fileChanges.length} 项</h4>
      {result.fileChanges.length === 0 ? <p>没有文件改动</p> : <ul>{result.fileChanges.map((item) => <li key={item.path} data-change={item.change}>
        <span>{({ added: "新增", modified: "修改", deleted: "删除" })[item.change]}</span><code>{item.path}</code>
      </li>)}</ul>}
    </section> : paths.length > 0 && <section><h4>报告的改动文件</h4>
      <ul>{paths.map((path, index) => <li key={index}><code>{path}</code></li>)}</ul>
    </section>}
    {result.changesetArtifactId && !result.fileChanges && <details className="chat-activity">
      <summary>{workspaceKind === "git_worktree" ? "Git 改动记录" : "改动记录"}</summary>
      <p><code>{result.changesetArtifactId}</code></p>
    </details>}
    <details className="chat-activity chat-delivery-source">
      <summary>结构化交付原文</summary>
      <pre><code>{JSON.stringify(output, null, 2)}</code></pre>
    </details>
  </>;
}

function stringList(value: unknown): string[] {
  return Array.isArray(value) ? value.filter((item): item is string => typeof item === "string") : [];
}

function recordList(value: unknown): Record<string, unknown>[] {
  return Array.isArray(value) ? value.filter((item): item is Record<string, unknown> => !!item && typeof item === "object") : [];
}
