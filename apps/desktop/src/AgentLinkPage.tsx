import { ActionIcon, Alert, Badge, Button, Checkbox } from "@mantine/core";
import { invoke } from "@tauri-apps/api/core";
import { Check, Copy, FileCheck, Link2, RefreshCw, ScanLine, Square, Tags, Unplug } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { toUiError } from "./uiError";
import { useAgentLinkMotion, useAgentLinkPrompt } from "./useAgentLinkPrompt";

type AssetType = "model" | "motion" | "scene";
export type AgentLinkScope = {
  rootIds: string[] | null;
  assetTypes: AssetType[];
  onlyUnrecognized: boolean;
  recognizeDuringScan: boolean;
};
type Root = { id: string; displayName: string; enabled: boolean; assetType: AssetType };
export type AgentLinkEvent = { id: string; time: string; operation: string; phase: string; message: string; percent: number | null; details: Record<string, unknown> };
type AgentLinkControl = { sessionId: string; requestId: string; status: "requested" | "acknowledged"; requestedAtMs: number; acknowledgedAtMs: number | null };
export type AgentLinkSnapshot = {
  sessionId: string; status: "waiting" | "active" | "finished" | "cancelled" | "disconnected";
  agentName: string; percent: number | null; scope: AgentLinkScope; prompt: string;
  cliAvailable: boolean; skillAvailable: boolean; events: AgentLinkEvent[];
  revision: number; libraryRevision: number; error: string | null;
  agentControl?: AgentLinkControl | null;
};
const statusLabels = { waiting: "等待连接", active: "正在接管", finished: "已完成", cancelled: "已取消", disconnected: "连接已断开" };
const operationLabels: Record<string, string> = { "agent-identify": "Agent 连接", "agent-inspect": "资产检查", "agent-tags": "追加标签", "agent-sync-cards": "资源卡同步", "agent-log": "进度", "agent-finish": "完成", "agent-cancel": "取消接管", "agent-stop": "终止 Agent", "agent-session": "新会话" };
const summaryKeys: Record<string, string> = { assets: "资产", items: "读取", changed: "新增", blockedByUser: "移除覆盖", completed: "完成", failed: "失败" };
const activityIcons = { "agent-inspect": ScanLine, "agent-tags": Tags, "agent-sync-cards": FileCheck };

function PanelEffects() {
  return <span className="agentlink-panel-effects" aria-hidden="true"><span className="agentlink-panel-glow" /><span className="agentlink-panel-sweep" /><span className="agentlink-panel-settle" /></span>;
}

function ActivityGlyph({ status, operation }: { status: AgentLinkSnapshot["status"]; operation: string }) {
  const Icon = status === "finished" ? Check : status === "cancelled" ? Square : status === "disconnected" ? Unplug
    : status === "active" ? activityIcons[operation as keyof typeof activityIcons] ?? Link2 : Link2;
  return <span className="agentlink-activity" aria-hidden="true" title={status === "active" ? `最近操作：${operationLabels[operation] ?? "Agent 连接"}` : statusLabels[status]}>
    <svg className="agentlink-activity-orbit" viewBox="0 0 24 24" fill="none"><circle cx="12" cy="12" r="10" stroke="currentColor" strokeOpacity=".16" /><circle cx="12" cy="12" r="10" stroke="currentColor" strokeWidth="1.3" strokeDasharray="38 25" strokeLinecap="round" /></svg>
    <Icon size={13} strokeWidth={1.7} />
  </span>;
}

async function copyText(value: string): Promise<void> {
  try { await navigator.clipboard.writeText(value); return; } catch { /* Use the WebView clipboard fallback. */ }
  const previous = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  const input = document.createElement("textarea"); input.value = value; input.style.position = "fixed"; input.style.opacity = "0";
  document.body.appendChild(input); input.select();
  try { if (!document.execCommand("copy")) throw new Error("复制失败，请选择文字后手动复制。"); }
  finally { input.remove(); previous?.focus({ preventScroll: true }); }
}

export function AgentLinkPage({ active, initialScope, roots, onLibraryChanged }: {
  active: boolean; initialScope: AgentLinkScope; roots: Root[]; onLibraryChanged: () => Promise<void>;
}) {
  const [snapshot, setSnapshot] = useState<AgentLinkSnapshot | null>(null);
  const [scopeOpen, setScopeOpen] = useState(true);
  const [scope, setScope] = useState(initialScope);
  const [dirty, setDirty] = useState(false);
  const [stalePrompt, setStalePrompt] = useState(false);
  const [error, setError] = useState("");
  const [connectionError, setConnectionError] = useState("");
  const [busy, setBusy] = useState(false);
  const [followLog, setFollowLog] = useState(true);
  const [copied, setCopied] = useState<"prompt" | "log" | null>(null);
  const [documentVisible, setDocumentVisible] = useState(() => !document.hidden);
  const motion = useAgentLinkMotion();
  const { text: prompt, revealing, generate, reveal, edit, fullText } = useAgentLinkPrompt(active && documentVisible, motion);
  const [stopControl, setStopControl] = useState<AgentLinkControl | null>(null);
  const [reloadedSession, setReloadedSession] = useState("");
  const [freshEvents, setFreshEvents] = useState<Set<string>>(() => new Set());
  const [settling, setSettling] = useState(false);
  const current = useRef<AgentLinkSnapshot | null>(null);
  const dirtyRef = useRef(false);
  const scopeApplied = useRef(false);
  const initial = useRef(initialScope);
  const onChanged = useRef(onLibraryChanged);
  const logBody = useRef<HTMLDivElement | null>(null);
  const inFlight = useRef(false);
  const pollVersion = useRef(0);
  const pollInFlight = useRef<Promise<void> | null>(null);
  const copyTimer = useRef<number | null>(null);
  const settleTimer = useRef<number | null>(null);
  const freshTimer = useRef<number | null>(null);
  const visible = useRef(active && documentVisible);
  visible.current = active && documentVisible;
  onChanged.current = onLibraryChanged;

  const accept = useCallback((next: AgentLinkSnapshot, replacePrompt = false) => {
    const previous = current.current;
    if (previous?.sessionId === next.sessionId && next.revision < previous.revision) return;
    if (!replacePrompt && previous?.sessionId === next.sessionId && next.revision === previous.revision
      && next.status === previous.status && next.cliAvailable === previous.cliAvailable
      && next.skillAvailable === previous.skillAvailable && next.error === previous.error) return;
    current.current = next; setSnapshot(next); setScope(next.scope);
    setStopControl((signal) => next.agentControl ?? (signal?.sessionId === next.sessionId ? signal : null));
    // Animate only newly received records, never restored history or offscreen work.
    const sameSession = previous?.sessionId === next.sessionId;
    const previousIds = new Set(previous?.events.map((event) => event.id));
    const arrivals = visible.current && sameSession ? next.events.filter((event) => !previousIds.has(event.id)).slice(-6).map((event) => event.id) : [];
    if (freshTimer.current !== null) window.clearTimeout(freshTimer.current);
    freshTimer.current = null; setFreshEvents(new Set(arrivals));
    if (arrivals.length) freshTimer.current = window.setTimeout(() => { setFreshEvents(new Set()); freshTimer.current = null; }, 950);
    if (sameSession && previous?.status === "active" && next.status === "finished" && visible.current) {
      if (settleTimer.current !== null) window.clearTimeout(settleTimer.current);
      setSettling(true); settleTimer.current = window.setTimeout(() => { setSettling(false); settleTimer.current = null; }, 950);
    } else if (next.status !== "finished" || !sameSession) {
      if (settleTimer.current !== null) window.clearTimeout(settleTimer.current);
      settleTimer.current = null; setSettling(false);
    }
    if (replacePrompt || !dirtyRef.current) {
      if (replacePrompt || next.prompt !== fullText()) generate(next.prompt, replacePrompt || !previous || !sameSession);
      setDirty(false); dirtyRef.current = false; setStalePrompt(false);
    }
    else if (previous && (previous.sessionId !== next.sessionId || JSON.stringify(previous.scope) !== JSON.stringify(next.scope))) { reveal(); setStalePrompt(true); }
    if (previous && (next.libraryRevision !== previous.libraryRevision || (next.status === "finished" && previous.status !== "finished"))) {
      void onChanged.current().catch((reason) => setError(toUiError(reason)));
    }
  }, [generate, reveal]);

  useEffect(() => {
    let disposed = false; let timer = 0;
    ++pollVersion.current;
    if (!active || !documentVisible) return () => { disposed = true; };
    const poll = async () => {
      if (pollInFlight.current) {
        await pollInFlight.current;
        if (!disposed) void poll();
        return;
      }
      let release!: () => void;
      const pending = new Promise<void>((resolve) => { release = resolve; });
      pollInFlight.current = pending;
      const version = pollVersion.current;
      try {
        if (!inFlight.current) {
          let next = await invoke<AgentLinkSnapshot>("agentlink_open");
          if (disposed || version !== pollVersion.current) return;
          if (!scopeApplied.current && next.status !== "active") {
            const assetTypes = initial.current.assetTypes.length ? initial.current.assetTypes : ["model", "motion", "scene"];
            const enabledRootIds = new Set(roots.filter((root) => root.enabled && assetTypes.includes(root.assetType)).map((root) => root.id));
            const initialValue = {
              ...initial.current,
              assetTypes,
              rootIds: initial.current.rootIds === null ? null : initial.current.rootIds.filter((id) => enabledRootIds.has(id)),
            };
            next = await invoke<AgentLinkSnapshot>("agentlink_scope_set", { scope: initialValue });
            if (disposed || version !== pollVersion.current) return;
          }
          scopeApplied.current = true;
          accept(next); setConnectionError("");
        }
      } catch (reason) { if (!disposed) setConnectionError(toUiError(reason)); }
      finally {
        if (pollInFlight.current === pending) pollInFlight.current = null;
        release();
        if (!disposed) timer = window.setTimeout(poll, 800);
      }
    };
    void poll();
    return () => { disposed = true; window.clearTimeout(timer); };
  }, [active, documentVisible, accept]);

  useEffect(() => {
    if (active && followLog && logBody.current) logBody.current.scrollTop = logBody.current.scrollHeight;
  }, [active, followLog, snapshot?.revision]);
  useEffect(() => {
    const changed = () => setDocumentVisible(!document.hidden);
    document.addEventListener("visibilitychange", changed);
    return () => document.removeEventListener("visibilitychange", changed);
  }, []);
  useEffect(() => {
    if (!active || !documentVisible) {
      setFreshEvents(new Set()); setSettling(false);
      if (settleTimer.current !== null) window.clearTimeout(settleTimer.current);
      if (freshTimer.current !== null) window.clearTimeout(freshTimer.current);
      settleTimer.current = null;
      freshTimer.current = null;
    }
  }, [active, documentVisible]);
  useEffect(() => () => {
    if (copyTimer.current !== null) window.clearTimeout(copyTimer.current);
    if (settleTimer.current !== null) window.clearTimeout(settleTimer.current);
    if (freshTimer.current !== null) window.clearTimeout(freshTimer.current);
  }, []);

  async function action(command: string, args: Record<string, unknown> = {}, replacePrompt = false) {
    if (inFlight.current) return;
    inFlight.current = true; ++pollVersion.current; setBusy(true); setError("");
    try { accept(await invoke<AgentLinkSnapshot>(command, args), replacePrompt); }
    catch (reason) { setError(toUiError(reason)); }
    finally { inFlight.current = false; setBusy(false); }
  }
  async function stopAgent() {
    if (inFlight.current) return;
    inFlight.current = true; ++pollVersion.current; setBusy(true); setError("");
    try { setStopControl(await invoke<AgentLinkControl>("agentlink_stop_agent")); }
    catch (reason) { setError(`终止请求状态未知，请等待会话刷新后再检查：${toUiError(reason)}`); }
    finally { inFlight.current = false; setBusy(false); }
  }
  async function reloadResults() {
    if (inFlight.current) return;
    const session = current.current?.sessionId;
    inFlight.current = true; setBusy(true); setError("");
    try { await onChanged.current(); if (session) setReloadedSession(session); }
    catch (reason) { setError(toUiError(reason)); }
    finally { inFlight.current = false; setBusy(false); }
  }
  async function changeScope(next: AgentLinkScope) {
    await action("agentlink_scope_set", { scope: next });
    if (dirtyRef.current && JSON.stringify(current.current?.scope) === JSON.stringify(next)) setStalePrompt(true);
  }
  async function copy(which: "prompt" | "log") {
    try {
      if (which === "prompt") reveal();
      const value = which === "prompt" ? fullText() : (snapshot?.events ?? []).map((event) => `${event.time} [${operationLabels[event.operation] ?? event.operation}] ${event.message}`).join("\n");
      await copyText(value); setCopied(which);
      if (copyTimer.current !== null) window.clearTimeout(copyTimer.current);
      copyTimer.current = window.setTimeout(() => setCopied(null), 1800);
    } catch (reason) { setError(toUiError(reason)); }
  }
  const control = snapshot?.agentControl ?? stopControl;
  const connected = snapshot?.status === "active" && !control;
  const events = snapshot?.events ?? [];
  const progress = control ? null : snapshot?.percent ?? null;
  const visualStatus = connectionError || snapshot?.error ? "disconnected" : control ? "cancelled" : snapshot?.status ?? "waiting";
  const completion = visualStatus === "finished" ? [...events].reverse().find((event) => event.operation === "agent-finish" && event.phase === "finished") : null;
  const recentOperation = [...events].reverse().find((event) => event.operation in activityIcons || event.operation === "agent-identify" || event.operation === "agent-session")?.operation ?? "agent-identify";
  const typeOptions: { value: AssetType; label: string }[] = [
    { value: "model", label: "模型" }, { value: "motion", label: "动作" }, { value: "scene", label: "场景" },
  ];
  const scopeRoots = roots.filter((root) => root.enabled && scope.assetTypes.includes(root.assetType));
  const selectedRootIds = scope.rootIds === null ? scopeRoots.map((root) => root.id) : scope.rootIds;
  const selectedRootSet = new Set(selectedRootIds);
  const selectedAvailableRootCount = scopeRoots.filter((root) => selectedRootSet.has(root.id)).length;
  const unavailableRootIds = scope.rootIds?.filter((id) => !scopeRoots.some((root) => root.id === id)) ?? [];
  function changeAssetType(type: AssetType, checked: boolean) {
    const assetTypes = checked ? [...new Set([...scope.assetTypes, type])] : scope.assetTypes.filter((item) => item !== type);
    if (!assetTypes.length) return;
    const rootIds = scope.rootIds === null ? null : scope.rootIds.filter((id) => {
      const root = roots.find((item) => item.id === id);
      return root?.enabled && assetTypes.includes(root.assetType);
    });
    void changeScope({ ...scope, assetTypes, rootIds });
  }
  function changeRoot(rootId: string, checked: boolean) {
    const selected = new Set(scope.rootIds ?? scopeRoots.map((root) => root.id));
    if (checked) selected.add(rootId); else selected.delete(rootId);
    const rootIds = [...selected];
    const allAvailableSelected = scopeRoots.length > 0 && rootIds.length === scopeRoots.length
      && scopeRoots.every((root) => selected.has(root.id));
    void changeScope({ ...scope, rootIds: allAvailableSelected ? null : rootIds });
  }
  return <section className={`agentlink-page ${settling ? "is-settling" : ""}`} data-status={visualStatus} data-animate={active && documentVisible && motion && !connectionError && !snapshot?.error} hidden={!active} aria-label="AgentLink">
    <div className="agentlink-heading"><div className="studio-session"><h1>AgentLink</h1>
        <Button variant="light" aria-expanded={scopeOpen} onClick={()=>setScopeOpen(!scopeOpen)}>{scopeOpen ? "收起范围" : "查看范围"} · {scope.assetTypes.length} 类 / {selectedAvailableRootCount} 个目录</Button></div>
      <div className="agentlink-session-controls">
        <Badge variant="light" color={visualStatus === "active" ? "blue" : visualStatus === "finished" ? "green" : "gray"} className={`agentlink-status ${visualStatus === "active" ? "is-active" : ""}`}><span className="agentlink-status-dot" />{snapshot ? statusLabels[visualStatus] : "正在连接"}{snapshot?.agentName ? ` · ${snapshot.agentName}` : ""}</Badge>
        {connected ? <><Button variant="light" color="red" disabled={busy} leftSection={<Square size={13} />} onClick={() => void stopAgent()}>终止 Agent</Button><Button variant="subtle" color="gray" disabled={busy} onClick={() => void action("agentlink_cancel")}>取消接管</Button></>
          : <Button variant="subtle" disabled={busy || !snapshot || snapshot.status === "disconnected" || !!connectionError} leftSection={<RefreshCw size={15} />} onClick={() => void action("agentlink_new_session")}>{visualStatus === "waiting" ? "新会话" : "重新开始"}</Button>}
      </div>
    </div>
    {(error || connectionError || snapshot?.error) && <Alert role="alert" color="red" title="AgentLink">{error || connectionError || snapshot?.error}</Alert>}
    {snapshot && (!snapshot.cliAvailable || !snapshot.skillAvailable) && <Alert role="alert" color="yellow">便携目录缺少 CLI 或标签 Skill，请使用完整便携包。</Alert>}
    {control && <Alert role="status" color={control.status === "acknowledged" ? "gray" : "yellow"} title={control.status === "acknowledged" ? "Agent 已确认终止" : "终止命令已发送，等待 Agent 确认"}>本会话已停止接受新操作，已提交结果保留。{control.status === "requested" ? "Agent 需要通过检查点确认并结束当前任务。" : "确认仅表示当前任务响应了终止请求。"}</Alert>}
    {visualStatus === "finished" && <div className="agentlink-completion" role="status"><div><strong>本次任务已完成</strong><p>{completion?.message ?? "Agent 已报告完成，可重载资产结果。"}</p></div><Button variant="light" color="green" disabled={busy} leftSection={<RefreshCw size={14} />} onClick={() => void reloadResults()}>{reloadedSession === snapshot?.sessionId ? "结果已重载" : "重载结果"}</Button></div>}
    {scopeOpen && <div className="agentlink-scope">
      <div className="agentlink-scope-group">
        <span className="agentlink-scope-label">项目类型</span>
        <div className="agentlink-scope-checkboxes" role="group" aria-label="AgentLink 项目类型">
          {typeOptions.map((option) => <Checkbox key={option.value} size="xs" label={option.label} checked={scope.assetTypes.includes(option.value)} disabled={busy || connected || !snapshot || (scope.assetTypes.length === 1 && scope.assetTypes.includes(option.value))} onChange={(event) => changeAssetType(option.value, event.currentTarget.checked)} />)}
        </div>
      </div>
      <div className="agentlink-scope-group">
        <div className="agentlink-scope-heading"><span className="agentlink-scope-label">项目目录</span><span className="agentlink-scope-count">已选 {selectedAvailableRootCount} / {scopeRoots.length}</span></div>
        <div className="agentlink-scope-checkboxes" role="group" aria-label="AgentLink 项目目录">
          <Checkbox size="xs" label="全部已启用项目" checked={scope.rootIds === null} disabled={busy || connected || !snapshot} onChange={(event) => void changeScope({ ...scope, rootIds: event.currentTarget.checked ? null : [] })} />
          {scopeRoots.map((root) => <Checkbox key={root.id} size="xs" label={root.displayName} title={root.displayName} checked={selectedRootSet.has(root.id)} disabled={busy || connected || !snapshot} onChange={(event) => changeRoot(root.id, event.currentTarget.checked)} />)}
          {unavailableRootIds.map((id) => <Checkbox key={id} size="xs" label={`${roots.find((root) => root.id === id)?.displayName ?? "原项目"} · 不可用`} checked disabled={busy || connected || !snapshot} onChange={() => changeRoot(id, false)} />)}
          {!scopeRoots.length && <span className="agentlink-scope-empty">所选类型没有已启用项目目录</span>}
        </div>
      </div>
      <div className="agentlink-scope-options">
        <div className="agentlink-scope-policy">
          <Checkbox size="xs" label="只处理尚无 Agent 标签的资产" checked={scope.onlyUnrecognized} disabled={busy || connected || !snapshot} onChange={(event) => void changeScope({ ...scope, onlyUnrecognized: event.currentTarget.checked })} />
          <span>关闭后重做所选范围内的全部资产，并保留已有标签。</span>
        </div>
        <Checkbox size="xs" label="扫描期间持续识别新发现的资产" checked={scope.recognizeDuringScan} disabled={busy || connected || !snapshot} onChange={(event) => void changeScope({ ...scope, recognizeDuringScan: event.currentTarget.checked })} />
      </div>
      {connected && <span className="agentlink-scope-note">接管期间范围已固定</span>}
    </div>}
    <div className="agentlink-panels">
      <div className="agentlink-panel prompt-panel">
        <PanelEffects />
        <div className="agentlink-panel-header"><h2>Prompt</h2><div><Button size="compact-xs" variant="subtle" leftSection={<RefreshCw size={14} />} disabled={busy || !snapshot} onClick={() => void action("agentlink_open", {}, true)}>{dirty || stalePrompt ? "生成新版本" : "重新生成"}</Button><Button size="compact-xs" variant="light" leftSection={copied === "prompt" ? <Check size={14} /> : <Copy size={14} />} disabled={!fullText() || stalePrompt} onClick={() => void copy("prompt")}>{copied === "prompt" ? "已复制" : "复制"}</Button></div></div>
        {stalePrompt && <div className="agentlink-prompt-warning" role="status">范围或会话已变化，请重新生成 Prompt。</div>}
        <textarea className="agentlink-prompt" aria-label="AgentLink Prompt" spellCheck={false} value={prompt} placeholder={revealing ? "正在显示已生成的 Prompt…" : "正在读取当前资产范围的 Prompt…"} onFocus={reveal} onCopy={(event) => { if (revealing) { event.preventDefault(); event.clipboardData.setData("text/plain", fullText()); reveal(); } }} onChange={(event) => {edit(event.target.value);setDirty(true);dirtyRef.current=true;}} />
        <div className="agentlink-panel-footer"><span>{dirty ? "已编辑" : revealing ? "正在分段显示 · 复制或编辑将立即显全" : "当前资产范围"}</span><span>{fullText().length.toLocaleString()} 字符</span></div>
      </div>
      <div className="agentlink-panel log-panel">
        <PanelEffects />
        <div className="agentlink-panel-header"><h2>Log <ActivityGlyph status={visualStatus} operation={recentOperation} /></h2><div><ActionIcon variant="subtle" aria-label="复制 AgentLink 日志" title="复制日志" disabled={!events.length} onClick={() => void copy("log")}>{copied === "log" ? <Check size={15} /> : <Copy size={15} />}</ActionIcon><Button size="compact-xs" variant="subtle" leftSection={<RefreshCw size={14} />} disabled={busy} onClick={() => void onChanged.current().catch((reason) => setError(toUiError(reason)))}>刷新资产</Button></div></div>
        {(progress !== null || connected) && <div className={`agentlink-progress ${progress === null ? "is-indeterminate" : ""}`}><div className="agentlink-progress-track" role="progressbar" aria-label="Agent 接管进度" aria-valuemin={0} aria-valuemax={100} aria-valuenow={progress ?? undefined}><div className="agentlink-progress-fill" style={{ transform: `scaleX(${(progress ?? 100) / 100})` }}><i className="agentlink-progress-sheen" aria-hidden="true" /></div></div><span>{progress === null ? "—" : `${progress}%`}</span></div>}
        <div className="agentlink-log" ref={logBody} role="log" aria-label="AgentLink 操作日志" aria-live="polite" aria-relevant="additions">
          {!events.length && <div className="agentlink-log-empty"><Unplug size={25} strokeWidth={1.3} /><strong>暂无操作记录</strong><span>Agent 连接后会显示检查、标签与资源卡同步记录。</span></div>}
          {events.map((event) => <article key={event.id} className={`agentlink-event phase-${event.phase} ${freshEvents.has(event.id) ? "is-new" : ""}`}><div className="agentlink-event-heading"><strong>{operationLabels[event.operation] ?? event.operation}</strong><time dateTime={event.time}>{new Date(event.time).toLocaleTimeString("zh-CN",{hour12:false})}</time></div><p>{event.message}</p>{Object.entries(event.details).some(([key,value]) => summaryKeys[key] && typeof value === "number") && <dl>{Object.entries(event.details).filter(([key,value]) => summaryKeys[key] && typeof value === "number").map(([key,value]) => <div key={key}><dt>{summaryKeys[key]}</dt><dd>{String(value)}</dd></div>)}</dl>}</article>)}
        </div>
        <div className="agentlink-panel-footer"><Checkbox size="xs" label="跟随最新日志" checked={followLog} onChange={(event) => setFollowLog(event.target.checked)} /><span>{events.length} 条记录</span></div>
      </div>
    </div>
  </section>;
}
