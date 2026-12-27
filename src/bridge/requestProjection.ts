import type { ReplyUsage, RequestTrace, RequestView } from './storage';

type Part = { id: string; kind: string; executionId?: string; modelRequestId?: string; tool?: { id: string }; final?: boolean };

export function usageSegment(value: ReplyUsage) {
  return { id: 'cli-usage', kind: 'usage', native: true, usage: { inputTokens: value.input, outputTokens: value.output,
    cacheReadInputTokens: value.cached, cacheCreationInputTokens: value.cacheWrite } };
}

/** One registry per watch, not per focused view. Do not accept a new owner or downgrade a receipt. */
export function updateRequest(rows: Map<string, RequestView>, execution: string, id: string | undefined, next: RequestView) {
  if (!id || next.executionId !== execution || id !== next.modelRequestId || !Number.isSafeInteger(next.ordinal) || next.ordinal < 0 ||
      !Number.isSafeInteger(next.usageRevision) || next.usageRevision < 0 || !['main','child','compaction'].includes(next.origin) ||
      (next.origin === 'child' ? !next.parentCallId : next.parentCallId !== undefined)) return false;
  const old = rows.get(id);
  if (old ? old.ordinal !== next.ordinal || old.origin !== next.origin || old.parentCallId !== next.parentCallId ||
      old.usageRevision > next.usageRevision || (old.state !== 'open' && next.state === 'open') : next.ordinal !== rows.size) return false;
  if (next.usage) {
    const fields = [next.usage.input, next.usage.output, next.usage.cached, next.usage.cacheWrite];
    if (!next.usageRevision || !fields.some(v => v !== null) || fields.some(v => v !== null && (!Number.isSafeInteger(v) || v < 0))) return false;
  } else if (next.usageRevision !== 0) return false;
  rows.set(id, { ...next, completedAtMs: old?.completedAtMs ?? next.completedAtMs, elapsedMs: old?.elapsedMs ?? next.elapsedMs,
    usage: old && old.usageRevision === next.usageRevision ? old.usage : next.usage });
  return true;
}

/** Preserve first-seen card order. A child receipt follows its parent call, never the last main answer. */
export function projectRequests(parts: Part[], requests: RequestView[], fallback?: ReturnType<typeof usageSegment>) {
  const scoped = requests.filter(r => r.usage);
  if (!scoped.length) return fallback ? [...parts, fallback] : parts;
  const last = new Map<string, number>(), first = new Map<string, number>(), calls = new Map<string, number>();
  parts.forEach((part, i) => {
    if (part.modelRequestId) {
      last.set(part.modelRequestId, i);
      if (!first.has(part.modelRequestId)) first.set(part.modelRequestId, i);
    }
    if (part.tool) calls.set(part.tool.id, i);
  });
  const buckets = new Map<number, object[]>();
  // Tool-only turns may have no stored text. Anchor them before the next known request on reload.
  let before = parts.length - 1;
  const anchors = new Map<string, number>();
  for (const row of requests.slice().reverse()) {
    const end = row.parentCallId ? calls.get(row.parentCallId) : last.get(row.modelRequestId);
    anchors.set(row.modelRequestId, end ?? before);
    if (end !== undefined) before = (first.get(row.modelRequestId) ?? end) - 1;
  }
  for (const r of scoped) {
    const index = anchors.get(r.modelRequestId)!;
    const list = buckets.get(index) ?? [];
    list.push({ ...usageSegment(r.usage!), id: `cli-usage-${r.modelRequestId}`, modelRequestId: r.modelRequestId,
      executionId: r.executionId, origin: r.origin, parentCallId: r.parentCallId, usageRevision: r.usageRevision,
      completedAtMs: r.completedAtMs, elapsedMs: r.elapsedMs });
    buckets.set(index, list);
  }
  return [...(buckets.get(-1) ?? []), ...parts.flatMap((p, i) => [p, ...(buckets.get(i) ?? [])])];
}

/** Only native-validated UTF-8 slices may replace the original assistant body. */
export function savedParts(trace: RequestTrace | undefined, id: string, parts: { id: string; kind: string; text: string }[], fallback?: ReturnType<typeof usageSegment>) {
  if (!trace || trace.format !== 1 || id !== `cli-reply-${trace.executionId}` ||
      trace.spans.map(s => s.text).join('') !== (parts.find(p => p.id === 'body')?.text ?? '')) return projectRequests(parts, [], fallback);
  const seen = new Map<string, RequestView>();
  for (const r of trace.requests) if (!updateRequest(seen, trace.executionId, r.modelRequestId, r)) return projectRequests(parts, [], fallback);
  const final = new Set(trace.finalSegments);
  const body = trace.spans.map(s => ({ id: `cli-${s.segment}`, kind: 'text', text: s.text,
    ...(s.modelRequestId && seen.has(s.modelRequestId) ? { executionId: trace.executionId, modelRequestId: s.modelRequestId, final: final.has(s.segment) } : {}) }));
  return projectRequests([...body, ...parts.filter(p => p.id !== 'body')], trace.requests, fallback);
}
