/** A measured latency as shown to the user; `latencyMs` is a whole number. */
export function formatLatency(latencyMs: number): string {
  return latencyMs < 1 ? "<1 ms" : `${latencyMs} ms`;
}
