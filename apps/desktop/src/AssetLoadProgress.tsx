import { createContext, useEffect, useState, useSyncExternalStore } from "react";
import { createLoadProgressTracker } from "./loadProgress";
import "./load-progress.css";

export const ThumbnailProgressContext = createContext<ReturnType<typeof createLoadProgressTracker> | null>(null);

export function AssetLoadProgress({ tracker, reading, label = "正在读取资产列表", loaded, error = "" }: {
  tracker: ReturnType<typeof createLoadProgressTracker>; reading: boolean; label?: string; loaded: number; error?: string;
}) {
  const thumbnails = useSyncExternalStore(tracker.subscribe, tracker.getSnapshot);
  const active = reading || thumbnails.pending > 0;
  const [elapsed, setElapsed] = useState(0);
  useEffect(() => {
    if (!active) { setElapsed(0); return; }
    const start = performance.now(); setElapsed(0);
    const timer = window.setInterval(() => setElapsed((performance.now() - start) / 1000), 250);
    return () => window.clearInterval(timer);
  }, [active, reading, label]);
  if (error || (!active && !thumbnails.failed)) return null;
  const text = reading ? label : thumbnails.pending ? "正在加载当前可见缩略图" : "缩略图载入结束";
  return <div className="asset-load-progress" aria-busy={active}>
    <div className="asset-load-progress-copy" role="status" aria-live="polite"><strong>{text}</strong><span>{reading && label !== "正在读取更多资产" ? "正在等待列表返回" : `已载入 ${loaded} 项`}{!reading && thumbnails.total > 0 ? ` · 缩略图已处理 ${thumbnails.settled}/${thumbnails.total}` : ""}{thumbnails.failed ? ` · ${thumbnails.failed} 项读取失败` : ""}</span></div>
    <span className="asset-load-elapsed" aria-live="off">{active ? `已等待 ${elapsed.toFixed(1)} 秒` : ""}</span>
    {reading ? <progress aria-label={label} /> : <progress aria-label="当前可见缩略图载入进度" value={thumbnails.settled} max={Math.max(1, thumbnails.total)} />}
  </div>;
}
