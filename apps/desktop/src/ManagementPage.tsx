import { Alert, Badge, Button, NativeSelect, Progress, TextInput } from "@mantine/core";
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import { activeThumbnailStatuses } from "./libraryState";
import { toUiError } from "./uiError";
import { useLibraryDialog } from "./LibraryDialog";
import "./management.css";
import { AssetLoadProgress, ThumbnailProgressContext } from "./AssetLoadProgress";
import { createLoadProgressTracker } from "./loadProgress";

type Asset = { statuses?: string[]; id: string; name: string; primarySource: string; assetType: string; cardStatus: string; hasThumbnail: boolean; updatedAt: string; thumbnailRevision?: string };
type Cursor = { name: string; id: string };
type Job = { id: string; status: string; progress: number; is_current?: boolean; asset_id?: string | null; error?: { message?: string; code?: string; recoverable?: boolean } | null };
type Props = {
  roots: { id: string; displayName: string }[];
  jobs: Job[];
  summary: Record<string, number>;
  thumbnail: (asset: Asset) => ReactNode;
  onPreview: (id: string) => Promise<void>;
  onSettings: () => void;
  onChanged: () => Promise<void>;
};
const cardLabels: Record<string, string> = { CardValid: "有效", CardMissing: "缺失", CardStale: "需更新", CardBroken: "损坏" };
const jobLabels: Record<string, string> = { Pending: "排队中", Parsing: "解析中", Rendering: "渲染中", Encoding: "编码中", Cancelling: "取消中", Completed: "已完成", Failed: "失败", Cancelled: "已取消" };

export function ManagementPage({ roots, jobs, summary, thumbnail, onPreview, onSettings, onChanged }: Props) {
  const dialogs = useLibraryDialog();
  const loadProgress = useMemo(() => createLoadProgressTracker(), []);
  const previousJobs = useRef(jobs);
  const [tab, setTab] = useState("cards");
  const [status, setStatus] = useState("all");
  const [rootId, setRootId] = useState("");
  const [query, setQuery] = useState("");
  const [search, setSearch] = useState("");
  const [assets, setAssets] = useState<Asset[]>([]);
  const [cursor, setCursor] = useState<Cursor | null>(null);
  const [revision, setRevision] = useState(0);
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [jobFilter, setJobFilter] = useState("active");
  const [currentFailedIds, setCurrentFailedIds] = useState<string[]>([]);
  const [failuresLoading, setFailuresLoading] = useState(true);
  const request = useRef(0);
  const loadingMore = useRef(false);
  const completed = summary.Completed ?? 0;
  const activeCount = Object.entries(summary).reduce((total, [state, count]) => total + (activeThumbnailStatuses.has(state) ? count : 0), 0);
  useEffect(() => {
    let active = true;
    setFailuresLoading(true);
    void invoke<string[]>("jobs_failed_ids")
      .then((ids) => { if (active) setCurrentFailedIds(ids); })
      .catch((reason) => { if (active) setError(toUiError(reason)); })
      .finally(() => { if (active) setFailuresLoading(false); });
    return () => { active = false; };
  }, [summary.Failed, completed, activeCount, revision]);
  useEffect(() => { const timer = window.setTimeout(() => setSearch(query.trim()), 300); return () => window.clearTimeout(timer); }, [query]);
  const params = { rootId: rootId || null, query: search || null, limit: 60, expression: status === "all" ? null : { op: "rule", field: status === "noThumbnail" ? "hasThumbnail" : "cardStatus", operator: "eq", value: status === "noThumbnail" ? false : status } };
  useEffect(() => {
    const id = ++request.current;
    loadingMore.current = false;
    setLoading(true); setError(""); setCursor(null);
    void invoke<{ items: Asset[]; nextCursor: Cursor | null }>("assets_page", { ...params, cursor: null })
      .then((page) => { if (id === request.current) { setAssets(page.items); setCursor(page.nextCursor); } })
      .catch((reason) => { if (id === request.current) { setAssets([]); setError(toUiError(reason)); } })
      .finally(() => { if (id === request.current) setLoading(false); });
    return () => { request.current++; };
  }, [rootId, search, status, revision, loadProgress]);
  const assetsRef = useRef(assets);
  assetsRef.current = assets;
  useEffect(() => {
    const previous = previousJobs.current;
    previousJobs.current = jobs;
    const ids = new Set(jobs.filter((job) => job.status === "Completed" && job.asset_id
      && previous.some((old) => old.id === job.id && old.status !== "Completed")
      && assetsRef.current.some((asset) => asset.id === job.asset_id)).map((job) => job.asset_id!));
    const id = request.current;
    for (const assetId of ids) {
      void invoke<Asset>("asset_inspect", { assetId }).then((asset) => {
        if (id === request.current) setAssets((items) => items.map((item) => item.id === asset.id ? asset : item));
      }).catch(() => {});
    }
  }, [jobs]);
  async function loadMore() {
    if (!cursor || loading || loadingMore.current) return;
    const id = request.current;
    loadingMore.current = true; setLoading(true);
    try {
      const page = await invoke<{ items: Asset[]; nextCursor: Cursor | null }>("assets_page", { ...params, cursor });
      if (id === request.current) { setAssets((current) => [...current, ...page.items]); setCursor(page.nextCursor); }
    } catch (reason) { if (id === request.current) setError(toUiError(reason)); }
    finally { if (id === request.current) { loadingMore.current = false; setLoading(false); } }
  }
  async function action(command: string, args: Record<string, unknown>, message: string) {
    if (busy) return;
    setBusy(true); setError(""); setNotice("");
    try {
      if (command === "jobs_retry_failed") {
        const jobIds = await invoke<string[]>("jobs_failed_ids");
        setCurrentFailedIds(jobIds);
        if (!jobIds.length) { setNotice("当前没有未解决的缩略图失败任务。"); return; }
        if (!await dialogs.confirm(`重试全库 ${jobIds.length} 个未解决的缩略图失败任务？\n每个资产仅取最新任务，已被后续成功或进行中任务替代的历史失败会跳过。范围不受当前筛选或最近 100 条列表限制。可能产生后台任务并占用 GPU。`)) return;
        args = { jobIds };
      }
      const result = await invoke<{ status?: string; message?: string; queued?: number | boolean; skipped?: number; failed?: number } | null>(command, args);
      setNotice(command === "card_verify" ? result?.message ?? `校验结果：${cardLabels[result?.status ?? ""] ?? result?.status}` : command === "jobs_retry_failed" ? `已入队 ${result?.queued ?? 0} 项，跳过 ${result?.skipped ?? 0} 项，失败 ${result?.failed ?? 0} 项。` : command === "jobs_retry" && result?.queued === false ? "该记录已有较新的任务，已刷新当前状态。" : message);
      setRevision((value) => value + 1);
      await onChanged();
    } catch (reason) { setError(toUiError(reason)); }
    finally { setBusy(false); }
  }
  const shownJobs = jobs.filter((job) => jobFilter === "all" || (jobFilter === "active" ? activeThumbnailStatuses.has(job.status) : job.status === jobFilter && (jobFilter !== "Failed" || job.is_current !== false)));
  return <ThumbnailProgressContext.Provider value={loadProgress}><section className="management-page" aria-label="资源管理">
    {dialogs.dialog}
    <header className="management-heading"><h1>资源管理</h1><div className="management-actions">
      <Button variant="subtle" disabled={busy || loading} onClick={() => { setRevision((value) => value + 1); void onChanged(); }}>刷新</Button>
      <Button onClick={onSettings}>预览与生成设置</Button>
      <Button disabled={busy || failuresLoading || !currentFailedIds.length} onClick={() => void action("jobs_retry_failed", {}, "")}>重试全库失败项 ({currentFailedIds.length})…</Button>
    </div></header>
    <nav className="management-switch" aria-label="管理视图">
      <button aria-pressed={tab==="cards"} onClick={()=>setTab("cards")}>资源卡与缩略图<strong>{assets.length}{cursor ? "+" : ""}</strong></button>
      {[["active","进行中",activeCount],["Failed","未解决失败",failuresLoading ? "…" : currentFailedIds.length],
        ["Completed","已完成",completed],["all","任务记录","全部"]].map(([value,label,count]) =>
          <button key={value} aria-pressed={tab==="jobs" && jobFilter===value} onClick={()=>{setTab("jobs"); setJobFilter(String(value));}}>{label}<strong>{count}</strong></button>)}
    </nav>
    {error && <Alert color="red" role="alert">{error}</Alert>}{notice && <Alert role="status">{notice}</Alert>}
    {tab === "cards" && <AssetLoadProgress tracker={loadProgress} reading={loading} label={loadingMore.current ? "正在读取更多资产" : "正在读取资源卡片"} loaded={assets.length} error={error} />}
    {tab === "cards" ? <>
      <div className="management-filters"><TextInput aria-label="搜索资源卡片" placeholder="搜索名称、路径或标签" value={query} onChange={(event) => setQuery(event.target.value)} /><NativeSelect aria-label="资源卡片目录" value={rootId} onChange={(event) => setRootId(event.target.value)}><option value="">全部目录</option>{roots.map((root) => <option key={root.id} value={root.id}>{root.displayName}</option>)}</NativeSelect><NativeSelect aria-label="资源卡片状态" value={status} onChange={(event) => setStatus(event.target.value)}><option value="all">全部状态</option>{Object.entries(cardLabels).map(([value, label]) => <option key={value} value={value}>资源卡{label}</option>)}<option value="noThumbnail">缺少缩略图</option></NativeSelect></div>
      <div className="management-list" inert={loading && !loadingMore.current} aria-busy={loading}>{assets.map((asset) => <article className="management-asset" key={asset.id}><button className="management-preview" aria-label={`预览 ${asset.name} 的缩略图`} onClick={() => void onPreview(asset.id).catch((reason) => setError(toUiError(reason)))}>{asset.hasThumbnail ? thumbnail(asset) : <span>暂无缩略图</span>}</button><div className="management-asset-info"><strong>{asset.name}</strong><span title={asset.primarySource}>{asset.primarySource}</span><div><Badge variant="light" color={asset.cardStatus === "CardValid" ? "teal" : "orange"}>{cardLabels[asset.cardStatus] ?? asset.cardStatus}</Badge> {asset.statuses?.includes("SkeletonPreview") && <Badge variant="light" color="blue">骨架静态预览</Badge>} {asset.statuses?.includes("PartialPreview") && <Badge variant="light" color="orange">部分预览</Badge>} {!asset.hasThumbnail && <Badge variant="light" color="gray">缺少缩略图</Badge>}</div></div><div className="management-actions"><Button disabled={busy} onClick={() => void action("card_verify", { assetId: asset.id }, "")}>校验</Button><Button disabled={busy} onClick={() => void action("thumbnail_regenerate", { assetId: asset.id }, "已加入缩略图生成队列。")}>重新生成</Button></div></article>)}</div>
      {loading ? <p role="status">正在读取资源卡片…</p> : !assets.length && !error ? <p className="management-empty">没有符合条件的资源卡片。</p> : null}
      {cursor && <Button disabled={loading} onClick={() => void loadMore()}>加载更多</Button>}
    </> : <>
      <div className="management-filters"><NativeSelect aria-label="筛选缩略图任务" value={jobFilter} onChange={(event) => setJobFilter(event.target.value)}><option value="active">进行中的任务</option><option value="Failed">未解决失败</option><option value="Completed">已完成任务</option><option value="Cancelled">已取消任务</option><option value="all">全部保留记录</option></NativeSelect><small>列表最多展示 100 条记录，优先显示进行中和未解决的失败任务。上方计数覆盖全库。</small></div>
      {shownJobs.map((job) => <article className="management-job" key={job.id}><div><strong>{assets.find((asset) => asset.id === job.asset_id)?.name ?? job.asset_id ?? "缩略图任务"}</strong><p>{jobLabels[job.status] ?? job.status}{job.is_current === false ? " · 已被后续任务替代" : ""}{job.error?.message ? ` · ${job.error.message}` : ""}</p>{job.error?.code?.startsWith("ModelSource") && <Badge color="orange">需修复源文件</Badge>}{activeThumbnailStatuses.has(job.status) && <Progress value={Math.max(0, Math.min(100, job.progress * 100))} aria-label="任务进度" />}</div>{activeThumbnailStatuses.has(job.status) && <Button disabled={busy || job.status === "Cancelling"} onClick={() => void action("jobs_cancel", { jobId: job.id }, "已请求取消任务。")}>取消</Button>}{["Failed", "Cancelled"].includes(job.status) && job.is_current !== false && <Button disabled={busy} onClick={() => void action("jobs_retry", { jobId: job.id }, "已重新加入队列。")}>{job.error?.code?.startsWith("ModelSource") ? "重新检查源文件" : "重试"}</Button>}</article>)}
      {!shownJobs.length && <p className="management-empty">最近的任务记录中没有匹配项。</p>}
    </>}
  </section></ThumbnailProgressContext.Provider>;
}
