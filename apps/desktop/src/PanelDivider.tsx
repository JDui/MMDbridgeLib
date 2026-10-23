import { useEffect, useRef, useState } from "react";
import { readPreference, writePreference } from "./preferences";

const clamp = (value: number, min: number, max: number) => Math.max(min, Math.min(max, value));
function storedWidth(key: string, fallback: number) {
  const value = Number(readPreference(key));
  return Number.isFinite(value) && value > 0 ? value : fallback;
}

export function usePanelWidths(inspectorVisible: boolean) {
  const [left, setLeft] = useState(() => storedWidth("mmdbridge-sidebar-width", 220));
  const [right, setRight] = useState(() => storedWidth("mmdbridge-inspector-width", 280));
  const [viewport, setViewport] = useState(window.innerWidth);
  useEffect(() => {
    const resize = () => setViewport(window.innerWidth);
    window.addEventListener("resize", resize);
    return () => window.removeEventListener("resize", resize);
  }, []);
  useEffect(() => writePreference("mmdbridge-sidebar-width", String(left)), [left]);
  useEffect(() => writePreference("mmdbridge-inspector-width", String(right)), [right]);
  // Reserve the middle pane and the four 8px outer/gutter spaces.
  const available = Math.max(1040, viewport) - 392;
  const rightWidth = clamp(right, 248, Math.min(480, available - 184));
  const leftMax = Math.min(420, available - (inspectorVisible ? rightWidth : 0));
  const leftWidth = clamp(left, 184, leftMax);
  return { leftWidth, rightWidth, leftMax, rightMax: Math.min(480, available - leftWidth), setLeft, setRight };
}

export function PanelDivider({ side, width, min, max, onChange }: {
  side: "left" | "right"; width: number; min: number; max: number; onChange: (width: number) => void;
}) {
  const drag = useRef<{ x: number; width: number } | null>(null);
  const [dragging, setDragging] = useState(false);
  function finish() { drag.current = null; setDragging(false); }
  return <div className={`panel-divider panel-divider-${side}${dragging ? " dragging" : ""}`}
    role="separator" aria-label={side === "left" ? "调整左侧栏宽度" : "调整右侧详情宽度"}
    aria-orientation="vertical" aria-valuemin={min} aria-valuemax={max} aria-valuenow={Math.round(width)} tabIndex={0}
    style={side === "left" ? { left: width + 8 } : { right: width + 8 }}
    onPointerDown={(event) => {
      if (event.button !== 0) return;
      event.preventDefault();
      event.currentTarget.focus();
      event.currentTarget.setPointerCapture(event.pointerId);
      drag.current = { x: event.clientX, width }; setDragging(true);
    }}
    onPointerMove={(event) => {
      if (!drag.current) return;
      const delta = (event.clientX - drag.current.x) * (side === "left" ? 1 : -1);
      onChange(clamp(drag.current.width + delta, min, max));
    }}
    onPointerUp={finish} onPointerCancel={finish} onLostPointerCapture={finish}
    onKeyDown={(event) => {
      const direction = side === "left" ? 1 : -1;
      let value = width;
      if (event.key === "ArrowLeft") value -= 16 * direction;
      else if (event.key === "ArrowRight") value += 16 * direction;
      else if (event.key === "Home") value = min;
      else if (event.key === "End") value = max;
      else return;
      event.preventDefault(); onChange(clamp(value, min, max));
    }} />;
}
