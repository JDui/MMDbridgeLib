import { useLayoutEffect, useRef, useState, type ReactNode, type KeyboardEvent } from "react";

// One scroll owner for the header, filters and gallery. Rows have exact geometry,
// so changing layout never needs to mount hidden probe cards or measure images.
type Layout = { columns: number; row: number; first: number; end: number };
export function AssetViewport<T extends { id: string }>({ items, parent, size, list, render, select, more }: {
  items: T[]; parent: HTMLElement; size: number; list: boolean;
  render: (item: T, index: number) => ReactNode;
  select: (item: T) => void; more: () => void;
}) {
  const host = useRef<HTMLDivElement>(null);
  const geometry = useRef<Layout | null>(null);
  const focus = useRef<number | null>(null);
  const [layout, setLayout] = useState<Layout>({ columns: 1, row: 260, first: 0, end: 0 });
  const gap = list ? 5 : 12;
  const count = items.length;
  useLayoutEffect(() => {
    const grid = host.current!;
    let frame = 0;
    function measure() {
      frame = 0;
      const width = grid.clientWidth;
      if (!width || !parent.clientHeight) return;
      const columns = list ? 1 : Math.max(1, Math.floor((width + gap) / (size + gap)));
      const row = list ? 69 : Math.round((width + gap) / columns - gap) + 72;
      const offset = grid.getBoundingClientRect().top - parent.getBoundingClientRect().top + parent.scrollTop;
      let y = parent.scrollTop - offset;
      const old = geometry.current;
      if (old && y > 0 && (old.columns !== columns || old.row !== row)) {
        const anchor = Math.floor(y / old.row) * old.columns;
        y = Math.floor(anchor / columns) * row + y % old.row * row / old.row;
        grid.style.height = Math.ceil(count / columns) * row + "px";
        parent.scrollTop = offset + y;
        y = parent.scrollTop - offset;
      }
      const first = Math.max(0, Math.floor(y / row) - 1) * columns;
      const end = Math.min(count, Math.max(1, Math.ceil((y + parent.clientHeight) / row) + 2) * columns);
      if (old && old.first === first && old.end === end && old.columns === columns && old.row === row) return;
      geometry.current = { columns, row, first, end };
      setLayout(geometry.current);
    }
    const schedule = () => { if (!frame) frame = requestAnimationFrame(measure); };
    const observer = new ResizeObserver(schedule);
    observer.observe(parent);
    observer.observe(grid);
    for (const child of parent.children) if (child !== grid) observer.observe(child);
    parent.addEventListener("scroll", schedule, { passive: true });
    measure();
    return () => { cancelAnimationFrame(frame); observer.disconnect(); parent.removeEventListener("scroll", schedule); };
  }, [parent, count, size, gap, list]);
  useLayoutEffect(() => {
    if (focus.current === null) return;
    const target = host.current?.querySelector<HTMLElement>('[data-slot="' + focus.current + '"] .asset-card');
    if (target) { target.focus({ preventScroll: true }); focus.current = null; }
  });
  const { columns, row, first, end } = layout;
  function navigate(e: KeyboardEvent, index: number) {
    if (e.altKey || e.ctrlKey || e.metaKey || !(e.target as HTMLElement).matches(".asset-card")) return;
    const step = Math.max(1, Math.floor(parent.clientHeight / row)) * columns;
    const targets: Record<string, number> = { ArrowRight: index + 1, ArrowLeft: index - 1, ArrowUp: index - columns,
      ArrowDown: index + columns, Home: 0, End: count - 1, PageUp: index - step, PageDown: index + step };
    if (!(e.key in targets)) return;
    e.preventDefault();
    if (targets[e.key] >= count) more();
    const next = Math.max(0, Math.min(targets[e.key], count - 1));
    if (!items[next]) return;
    const top = host.current!.getBoundingClientRect().top - parent.getBoundingClientRect().top + Math.floor(next / columns) * row;
    if (top < 0) parent.scrollTop += top - 4;
    else if (top + row > parent.clientHeight) parent.scrollTop += top + row - parent.clientHeight;
    focus.current = next;
    const target = host.current?.querySelector<HTMLElement>('[data-slot="' + next + '"] .asset-card');
    if (target) { target.focus({ preventScroll: true }); focus.current = null; }
    select(items[next]);
  }
  return <div ref={host} className={'rc-viewport' + (list ? ' rc-list' : '')} style={{ height: Math.ceil(count / columns) * row }}>
    <div className="asset-grid" style={{ position: "absolute", insetInline: 0, top: first / columns * row,
      gridTemplateColumns: "repeat(" + columns + ",minmax(0,1fr))", gridAutoRows: row - gap, gap }}>
      {items.slice(first, end).map((asset, i) => <div className="asset-grid-item" key={asset.id} data-slot={first + i}
        onKeyDown={(event) => navigate(event, first + i)}>{render(asset, first + i)}</div>)}
    </div>
  </div>;
}
