import { ChevronRight, LoaderCircle, Square } from "lucide-react";
import { useId, useMemo, useState } from "react";
import { api } from "./api";
import { ArchmageReply, CapabilityReply, ExecutionDetails, ExecutionDetailContent, capabilityForAttempt } from "./ChatCapabilityReply";
import { attemptReplies, runFailure, runStateLabel, type ChatTurn, type WorkspaceKind } from "./chatModel";
import { isActive } from "./model";
import { capabilityReplyId, RoutingProgress, routingStatus } from "./RoutingProgress";
import { useRunActivity } from "./useRunActivity";

type ChatTurnMessageProps = {
  turn: ChatTurn;
  workspaceKind: WorkspaceKind;
  onRefresh: () => void;
};

export function ChatUserMessage({ goal, teamName, state, label }: {
  goal: string;
  teamName: string;
  state: string;
  label: string;
}) {
  return <div className="chat-task">
    <div className="chat-task-meta">
      <strong>你</strong>
      <span>{teamName}</span>
      <span><i className={`status-dot ${state}`} />{label}</span>
    </div>
    <p>{goal}</p>
  </div>;
}

export function ChatTurnMessage({ turn, workspaceKind, onRefresh }: ChatTurnMessageProps) {
  const running = isActive(turn.state);
  const { activity, error, refresh } = useRunActivity(
    turn.runId,
    running || !turn.readyForContinuation,
    `${turn.state}:${turn.outcome}:${turn.readyForContinuation}`,
  );
  const [actionError, setActionError] = useState<string | null>(null);
  const [stopping, setStopping] = useState(false);
  const [showRunDetails, setShowRunDetails] = useState(false);
  const detailsId = useId();
  const replies = useMemo(
    () => activity ? attemptReplies(activity.snapshot, activity.events, activity.results) : [],
    [activity],
  );
  const messages = replies.filter((reply) => reply.result || reply.report?.message.trim());
  const activeAttempt = running && replies.find((reply) => !reply.result && (reply.state === "running" || reply.state === "ready"));
  const otherAttempts = replies.filter((reply) => reply !== activeAttempt && !reply.result && !reply.report?.message.trim());
  const final = activity?.events.find((event) => event.event_type === "archmage.final");
  const finalText = typeof final?.payload.message === "string" ? final.payload.message : null;
  const finalKind = final?.payload.kind;
  const finalLabel = finalKind === "clarification" ? "Archmage 的提问"
    : finalKind === "blocked" ? "Archmage 的阻塞说明" : "Archmage 最终答复";
  const finalBadge = finalKind === "clarification" ? "需要补充" : finalKind === "blocked" ? "阻塞说明" : "最终答复";
  const failure = activity && runFailure(activity.events, turn.state);
  const currentRoutingStatus = activity && routingStatus(activity.snapshot, activity.events);
  const activeName = activity && activeAttempt && capabilityForAttempt(activity.snapshot, activeAttempt).name;

  async function stopRun() {
    setActionError(null);
    setStopping(true);
    try {
      await api.cancelRun(turn.runId);
      onRefresh();
      await refresh();
    } catch (failure) {
      setActionError(String(failure));
    } finally {
      setStopping(false);
    }
  }

  return <article className="chat-turn" id={`turn-${turn.runId}`}>
    <ChatUserMessage goal={turn.goal} teamName={turn.teamName} state={turn.state} label={runStateLabel(turn.state, turn.outcome)} />
    {activity && messages.map((reply) => (
      <CapabilityReply key={reply.attemptId} reply={reply} {...activity} workspaceKind={workspaceKind} />
    ))}
    {running && !finalText && <div className="chat-turn-phase">
      <p className="chat-turn-status" role="status">
        <LoaderCircle className="spin" size={14} aria-hidden="true" />
        {currentRoutingStatus ?? (activeName && activeAttempt
          ? `${activeName} ${activeAttempt.state === "ready" ? "准备执行" : "正在执行"}`
          : turn.state === "running" ? "等待 Capability 回复" : "正在准备工作区")}
      </p>
      {activity && activeAttempt && <ExecutionDetails key={activeAttempt.attemptId} reply={activeAttempt} {...activity} workspaceKind={workspaceKind} />}
    </div>}
    {failure && !finalText && <p className="chat-turn-status chat-turn-reason">{failure.reason}</p>}
    {error && <p className="chat-turn-status" role="alert">{error}<button className="chat-action" onClick={() => void refresh()}>重试读取</button></p>}
    {actionError && <p className="chat-turn-status" role="alert">{actionError}</p>}
    {!running && !turn.readyForContinuation && !finalText && ["completed", "blocked", "failed"].includes(turn.state)
      && <p className="chat-turn-status" role="status"><LoaderCircle className="spin" size={14} />Archmage 正在整理最终答复</p>}
    {finalText && <ArchmageReply label={finalLabel} badge={finalBadge} message={finalText} />}
    <div className="chat-run-actions">
      <button className="chat-action chat-disclosure chat-run-toggle" aria-expanded={showRunDetails} aria-controls={detailsId}
        onClick={() => setShowRunDetails(!showRunDetails)}>
        <ChevronRight size={12} />运行详情
      </button>
      {running && <button className="chat-action chat-stop" disabled={stopping} onClick={() => void stopRun()}>
        <Square size={12} />{stopping ? "正在停止" : "停止运行"}
      </button>}
    </div>
    <div id={detailsId} hidden={!showRunDetails} className="chat-inline-details chat-run-details">
      {showRunDetails && <>
        {failure && <section>
          <h4>运行原因</h4>
          <p>{failure.reason}</p>
          {failure.time && <time dateTime={failure.time}>{new Date(failure.time).toLocaleTimeString()}</time>}
        </section>}
        {activity && <RoutingProgress snapshot={activity.snapshot} events={activity.events} results={activity.results} linkResults compact />}
        {activity && otherAttempts.length > 0 && <section>
          <h4>异常与未交付的执行</h4>
          {otherAttempts.map((reply) => <details className="chat-activity" key={reply.attemptId}>
            <summary>{capabilityForAttempt(activity.snapshot, reply).name} · {runStateLabel(reply.state)}</summary>
            <div className="chat-inline-details">
              <ExecutionDetailContent reply={reply} {...activity} workspaceKind={workspaceKind} />
            </div>
          </details>)}
        </section>}
      </>}
    </div>
  </article>;
}
