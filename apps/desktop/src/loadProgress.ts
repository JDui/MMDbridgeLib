export type LoadProgress = { total: number; settled: number; failed: number; pending: number };
export type LoadTicket = { finish: (success: boolean) => void; cancel: () => void };

// Only currently mounted previews participate. Cancellation and obsolete
// completions must not be counted as either success or failure.
export function createLoadProgressTracker() {
  const entries = new Map<symbol, "pending" | "ready" | "failed">();
  const listeners = new Set<() => void>();
  let snapshot: LoadProgress = { total: 0, settled: 0, failed: 0, pending: 0 };
  function publish() {
    let pending = 0, failed = 0;
    for (const state of entries.values()) { if (state === "pending") pending++; else if (state === "failed") failed++; }
    snapshot = { total: entries.size, settled: entries.size - pending, failed, pending };
    listeners.forEach((listener) => listener());
  }
  return {
    subscribe(listener: () => void) { listeners.add(listener); return () => { listeners.delete(listener); }; },
    getSnapshot: () => snapshot,
    reset() { entries.clear(); publish(); },
    begin(): LoadTicket {
      const id = Symbol(); entries.set(id, "pending"); publish();
      return {
        finish(success) { if (entries.get(id) !== "pending") return; entries.set(id, success ? "ready" : "failed"); publish(); },
        cancel() { if (entries.delete(id)) publish(); },
      };
    },
  };
}
