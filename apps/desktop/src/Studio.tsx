import { useEffect, useRef, useState, type ReactNode } from "react";
import { ArrowLeft, ArrowUpRight, Box, Check, ChevronLeft, ChevronRight, Clapperboard, Columns2, Folder, ImageOff, Layers3, Minus, Plus, X } from "lucide-react";

export type StudioAsset = {
  id: string; assetType: "model" | "motion" | "scene"; rootId: string; name: string;
  primarySource: string; assetDirectory: string; metadata: Record<string, unknown>;
  statuses: string[]; cardStatus: string; hasThumbnail: boolean;
  thumbnailRevision?: string; isFavorite: boolean; updatedAt: string;
};
export const kindNames = { model: "模型", motion: "动作", scene: "场景" };
export function titleOf(asset: StudioAsset) {
  return typeof asset.metadata.display_name === "string" ? asset.metadata.display_name : asset.name;
}
export function summaryOf(asset: StudioAsset) {
  const m = asset.metadata;
  if (typeof m.duration_seconds === "number") return m.duration_seconds.toFixed(1) + " 秒";
  if (typeof m.polygon_count === "number") return m.polygon_count.toLocaleString() + " 面";
  if (typeof m.total_frames === "number") return m.total_frames.toLocaleString() + " 帧";
  return typeof m.source_display_name === "string" ? m.source_display_name : asset.primarySource.split(/[\\/]/).pop();
}
export function Mark() {
  return <svg className="studio-mark" viewBox="0 0 40 40" fill="none" aria-hidden="true">
    <path fill="#3779ee" d="M2 11 19 2v9L2 21z"/><path fill="#59c8ec" d="m21 2 17 9v10L21 11z"/>
    <path fill="#2354c7" d="m2 24 17-10v24L2 28z"/><path fill="#6b8fff" d="m21 14 17 10v4L21 38z"/>
    <path fill="white" d="m20 10 2 8 8 2-8 2-2 8-2-8-8-2 8-2z"/>
  </svg>;
}
export function Placeholder({ asset }: { asset: StudioAsset }) {
  const Icon = { model: Box, motion: Clapperboard, scene: Layers3 }[asset.assetType];
  return <span className={'studio-placeholder ' + asset.assetType} aria-label="暂无缩略图">
    <svg viewBox="0 0 200 180" fill="none" stroke="currentColor" strokeWidth=".9" aria-hidden="true">
      {asset.assetType === "model" ? <g><path d="M100 15 161 51 161 126 100 164 39 126V51Z M39 51 100 87 161 51 M100 87v77 M100 15v72 M39 126 100 87 161 126"/><path d="m100 37 43 25v52l-43 27-43-27V62Z M57 62l43 25 43-25 M57 114l43-27 43 27"/></g>
        : asset.assetType === "motion" ? Array.from({length:8},(_,i)=><path key={i} d={'M12 '+(73+i*7)+' Q56 '+(-16+i*11)+' 100 '+(73+i*6)+' T188 '+(73+i*5)}/>)
        : <g>{[0,18,36,54].map(y=><path key={y} transform={'translate(0 '+y+')'} d="M100 21 172 61 100 103 28 61Z"/>)}</g>}
    </svg>
    <Icon size={28} strokeWidth={1.5}/><small>暂无缩略图</small>
  </span>;
}
type Asset = StudioAsset;
type RenderArt = (asset: Asset) => ReactNode;

export function CompareDock({ items, remove, clear, open, art }: {
  items: Asset[]; remove: (asset: Asset) => void; clear: () => void; open: () => void; art: RenderArt;
}) {
  if (!items.length) return null;
  return <section className="compare-dock" aria-label="对比栏">
    <Columns2 size={17}/><strong>对比 {items.length} / 4</strong>
    {items.map(asset => <button key={asset.id} title={'移除 ' + titleOf(asset)} onClick={() => remove(asset)}>
      <span>{art(asset)}</span><b>{titleOf(asset)}</b><X size={13}/></button>)}
    <button className="studio-quiet" onClick={clear}>清空</button>
    <button className="studio-primary" disabled={items.length < 2} onClick={open}>开始对比</button>
  </section>;
}

export function Comparison({ items, remove, close, art, launch, reveal, favorite, star }: {
  items: Asset[]; remove: (asset: Asset) => void; close: () => void; art: RenderArt;
  launch: (asset: Asset) => void; reveal: (asset: Asset) => void;
  favorite: (asset: Asset) => void; star: (asset: Asset) => ReactNode;
}) {
  const first = useRef<HTMLButtonElement>(null);
  useEffect(() => { first.current?.focus(); }, []);
  return <section className="studio-cover comparison" aria-label="并排对比">
    <header><button ref={first} onClick={close}><ArrowLeft size={17}/>返回</button><strong>并排对比</strong><span>{items.length} 项</span></header>
    <div className="compare-columns" style={{gridTemplateColumns:'repeat('+items.length+',minmax(0,1fr))'}}>
      {items.map(asset => <article key={asset.id}>
        <div className="compare-title"><h2 title={titleOf(asset)}>{titleOf(asset)}</h2>
          <button aria-label="切换收藏" aria-pressed={asset.isFavorite} onClick={() => favorite(asset)}>{star(asset)}</button>
          <button aria-label="移出对比" onClick={() => remove(asset)}><X size={16}/></button></div>
        <button className="compare-art" onClick={() => launch(asset)} title="打开预览">{art(asset)}</button>
        <dl>{[
          ["类型", asset.metadata.is_pose ? "姿势" : kindNames[asset.assetType]],
          ["格式", String(asset.metadata.file_type || asset.primarySource.split(".").pop()).toUpperCase()],
          ["面数", typeof asset.metadata.polygon_count === "number" ? asset.metadata.polygon_count.toLocaleString() : "—"],
          ["时长", typeof asset.metadata.duration_seconds === "number" ? asset.metadata.duration_seconds.toFixed(1)+" 秒" : "—"],
          ["目录", asset.assetDirectory]
        ].map(([k,v])=><div key={k}><dt>{k}</dt><dd title={v}>{v}</dd></div>)}</dl>
        <footer><button onClick={() => reveal(asset)}><Folder size={16}/>定位</button><button className="studio-primary" onClick={() => launch(asset)}>打开预览<ArrowUpRight size={15}/></button></footer>
      </article>)}
    </div>
  </section>;
}

export function FocusView({ item, items, index, more, art, close, choose, launch, pin, pinned, full, reveal, details, status, generate, star, favorite }: {
  item: Asset; items: Asset[]; index: number; more: boolean; art: RenderArt; close: () => void;
  choose: (asset: Asset) => void; launch: () => void; pin: () => void; pinned: boolean; full: boolean;
  reveal: () => void; details: ReactNode; status: ReactNode; generate: () => void; star: ReactNode; favorite: () => void;
}) {
  const back = useRef<HTMLButtonElement>(null);
  const [scale, setScale] = useState(1);
  const [offset, setOffset] = useState([0,0]);
  const drag = useRef<number[] | null>(null);
  const start = Math.max(0, Math.min(index - 4, items.length - 9));
  const reset = () => { setScale(1); setOffset([0,0]); };
  useEffect(() => { back.current?.focus({ preventScroll:true }); }, []);
  useEffect(() => { reset(); }, [item.id]);
  function zoom(delta: number) {
    const next = Math.max(1, Math.min(4, scale + delta));
    if (next === 1) reset(); else setScale(next);
  }
  return <section className="studio-cover focus-view" aria-label="资产详情">
    <header>
      <button ref={back} onClick={close} title="返回原位置 (Esc)"><ArrowLeft size={17}/>返回</button>
      <span className="studio-separator"/><strong>{titleOf(item)}</strong>
      <span>{index + 1} / {items.length}{more ? "+" : ""}</span>
      <div className="studio-spacer"/>
      <button onClick={favorite} aria-pressed={item.isFavorite}>{star}{item.isFavorite ? "已收藏" : "收藏"}</button>
      <button onClick={pin} disabled={full && !pinned} aria-pressed={pinned}><Columns2 size={16}/>{pinned ? "移出对比" : full ? "对比栏已满" : "加入对比"}</button>
      <button onClick={reveal}><Folder size={16}/>定位文件</button>
      <button className="studio-primary" onClick={launch}><Box size={17}/>{item.metadata.is_pose || /\.vpd$/i.test(item.primarySource) ? "查看姿势" : item.assetType === "motion" ? "播放动作" : "打开 3D"}</button>
    </header>
    <div className="focus-stage">
      <div className="focus-canvas" onWheel={e => { if (item.hasThumbnail) zoom(e.deltaY < 0 ? .25 : -.25); }}
        onPointerDown={e => { if (scale === 1 || e.button !== 0) return; e.currentTarget.setPointerCapture(e.pointerId); drag.current=[e.clientX-offset[0],e.clientY-offset[1]]; }}
        onLostPointerCapture={() => {drag.current=null;}}
        onPointerMove={e => { if (!drag.current) return; const rect=e.currentTarget.getBoundingClientRect();
          const max = Math.min(rect.width,rect.height)*(scale-1)/2;
          const clamp=(n:number)=>Math.max(-max,Math.min(max,n));
          setOffset([clamp(e.clientX-drag.current[0]),clamp(e.clientY-drag.current[1])]); }}
        onDoubleClick={reset} style={{cursor:scale>1?"grab":"default"}}>
        <div className="focus-picture" style={{transform:'translate('+offset[0]+'px,'+offset[1]+'px) scale('+scale+')'}}>{art(item)}</div>
      </div>
      {!item.hasThumbnail ? <button className="focus-generate" onClick={generate}><ImageOff size={16}/>生成缩略图</button> :
      <div className="focus-zoom"><button aria-label="缩小" onClick={()=>zoom(-.25)}><Minus size={15}/></button><button onClick={reset}>{Math.round(scale*100)}%</button><button aria-label="放大" onClick={()=>zoom(.25)}><Plus size={15}/></button></div>}
      <button className="focus-prev" aria-label="上一项" disabled={index <= 0} onClick={() => choose(items[index-1])}><ChevronLeft/></button>
      <button className="focus-next" aria-label="下一项" disabled={index+1>=items.length} onClick={() => choose(items[index+1])}><ChevronRight/></button>
    </div>
    <aside className="focus-info" key={item.id}>{status}{details}</aside>
    <div className="focus-strip" aria-label="相邻资产">
      {items.slice(start,start+9).map(asset=><button key={asset.id} aria-current={asset.id===item.id?"true":undefined} title={titleOf(asset)} onClick={()=>choose(asset)}>{art(asset)}</button>)}
    </div>
  </section>;
}
export function PickIcon({ active }: { active: boolean }) { return active ? <Check size={15}/> : <Columns2 size={15}/>; }
