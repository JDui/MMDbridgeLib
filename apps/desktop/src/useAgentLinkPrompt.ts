import { useCallback, useEffect, useRef, useState } from "react";

// Core-AgentLink's presentation contract: keep the complete model separate from
// the displayed buffer. Polling must never restart a reveal or overwrite edits.
export function useAgentLinkPrompt(visible: boolean, motion: boolean) {
  const [text, setText] = useState("");
  const [revealing, setRevealing] = useState(false);
  const [generation, setGeneration] = useState(0);
  const model = useRef("");
  const chars = useRef<string[]>([]);
  const cursor = useRef(0);
  const pending = useRef(false);
  const timer = useRef<number | null>(null);
  const stop = useCallback(() => {
    if (timer.current !== null) window.clearTimeout(timer.current);
    timer.current = null;
  }, []);
  const reveal = useCallback(() => {
    stop(); pending.current = false; cursor.current = chars.current.length;
    setRevealing(false); setText(model.current);
  }, [stop]);
  const generate = useCallback((value: string, animate: boolean) => {
    stop(); model.current = value; chars.current = Array.from(value); cursor.current = 0;
    pending.current = animate && motion && !!value;
    setRevealing(pending.current); setText(pending.current ? "" : value);
    setGeneration((version) => version + 1);
  }, [motion, stop]);
  const edit = useCallback((value: string) => {
    stop(); pending.current = false; model.current = value;
    setRevealing(false); setText(value);
  }, [stop]);
  useEffect(() => {
    stop();
    if (!motion) { reveal(); return; }
    if (!visible || !pending.current) return;
    const advance = () => {
      cursor.current = Math.min(chars.current.length, cursor.current + 60);
      setText(chars.current.slice(0, cursor.current).join(""));
      if (cursor.current < chars.current.length) timer.current = window.setTimeout(advance, 33);
      else { timer.current = null; pending.current = false; setRevealing(false); }
    };
    timer.current = window.setTimeout(advance, cursor.current === 0 ? 600 : 33);
    return stop;
  }, [visible, motion, generation, reveal, stop]);
  useEffect(() => stop, [stop]);
  return { text, revealing, generate, reveal, edit, fullText: () => model.current };
}

export function useAgentLinkMotion() {
  const allowed = () => document.documentElement.dataset.libraryMotion !== "off"
    && !window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  const [motion, setMotion] = useState(allowed);
  useEffect(() => {
    const changed = () => setMotion(allowed());
    const media = window.matchMedia("(prefers-reduced-motion: reduce)");
    const observer = new MutationObserver(changed);
    observer.observe(document.documentElement, { attributes: true, attributeFilter: ["data-library-motion"] });
    media.addEventListener("change", changed);
    changed();
    return () => { observer.disconnect(); media.removeEventListener("change", changed); };
  }, []);
  return motion;
}
