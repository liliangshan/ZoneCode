// @ts-check
/** @param {unknown} value @returns {value is number} */
function safeInteger(value) {
  return Number.isSafeInteger(value);
}

/** Shared by the bridge and the desktop renderer. Expand the original turn
 * range, consuming every saved turn and only the gaps visible on this mount.
 * @type {typeof import('./taskEvidence.js').alignedClear} */
export function alignedClear(liveAliases, b, liveRevision) {
  const aliases = b.executionAliases, tail = b.clearTail;
  let gaps = b.clearGaps;
  const end = b.viewRevision / 1_000_000;
  if (b.phase !== 'cleared' || !safeInteger(end) || end > 1_000_001 || !Array.isArray(aliases) || !aliases.length) return false;
  if (tail !== undefined) {
    if (gaps !== undefined || !Array.isArray(tail) || !tail.length || aliases.length + tail.length > 4096) return false;
    // A legacy tail has no interior holes. Its first ordinal is independent
    // of which, if any, of the temporary replies survived a remount.
    gaps = {format:1, start:end - tail.length - aliases.length,
      entries:tail.map((executionId,i) => ({executionId,ordinal:end - tail.length + i}))};
  }
  if (gaps?.format !== 1) return false;
  const {start, entries} = gaps;
  if (!safeInteger(start) || start < 1 || !Array.isArray(entries) || !entries.length ||
      end - start !== aliases.length + entries.length || end - start > 4096) return false;
  const seen = new Set();
  let saved = 0, gap = 0, live = 0, last;
  for (let turn = start; turn < end; turn++) {
    const entry = entries[gap];
    const missing = entry?.ordinal === turn;
    const id = missing ? entry.executionId : aliases[saved++];
    if (missing) gap++;
    if (typeof id !== 'string' || !id.trim() || seen.has(id) || (turn === start && id !== b.anchorId)) return false;
    seen.add(id);
    if (liveAliases[live] === id) { live++; last = turn; }
    else if (!missing) return false;
  }
  return saved === aliases.length && gap === entries.length && live === liveAliases.length &&
    (liveRevision === undefined || Math.floor(liveRevision / 1_000_000) === last);
}

/** @type {typeof import('./taskEvidence.js').verifiedClear} */
export function verifiedClear(old, next) {
  const a = old.taskView, b = next.taskView, kept = new Set(b.executionAliases);
  if (['succeeded','failed','cancelled','cleared'].includes(a.phase) || next.pending !== false ||
      b.viewRevision <= a.viewRevision || !alignedClear(a.executionAliases,b,a.viewRevision) ||
      next.segments.some(p => p.final || p.executionId === undefined || !kept.has(p.executionId))) return false;
  /** @param {typeof old} m */
  const body = m => m.segments.filter(p => p.kind === 'text' && !p.notice && p.executionId !== undefined && kept.has(p.executionId))
    .map(p => [p.executionId,p.modelRequestId ?? null,p.text]);
  return JSON.stringify(body(old)) === JSON.stringify(body(next));
}

/** With no saved predecessor, only a complete chain of keeps from the anchor
 * can settle a mounted reply. Remounting may drop local aliases, never add or
 * reorder them. No synthetic transcript row or durable body revision is needed.
 * @type {typeof import('./taskEvidence.js').verifiedLeadingKeeps} */
export function verifiedLeadingKeeps(message, q) {
  const a = message?.taskView, h = q?.items?.[0], links = q?.keptSteps;
  if (!a || a.phase !== 'review' || a.phaseLink || message.pending !== false || message.segments.some(p => p.final) ||
      !Array.isArray(links) || !links.length || links.length > 4096 || h?.displayTurn !== links.length ||
      q.paused !== 'manual' || h.state !== 'waiting' || h.executionId != null || h.itemId !== a.itemId ||
      h.displayAnchor !== a.anchorId || q.queueId !== a.queueId || !safeInteger(q.generation) ||
      !safeInteger(q.version) || q.version <= (a.phaseVersion ?? 0) ||
      !safeInteger(a.viewRevision) || a.viewRevision % 1_000_000 <= 0 ||
      Math.floor(a.viewRevision / 1_000_000) !== h.displayTurn) return false;
  const aliases = a.executionAliases, last = links.at(-1), one = q.keptStep;
  if (!aliases.length || !last || links[0]?.executionId !== a.anchorId || last.executionId !== aliases.at(-1) ||
      (one && (one.format !== 1 || one.turn !== h.displayTurn || one.executionId !== last.executionId ||
        one.generation !== last.generation || one.generation !== q.generation))) return false;
  const seen = new Set();
  let visible = 0;
  for (const [index, k] of links.entries()) {
    if (k?.format !== 1 || Object.keys(k).length !== 4 || k.turn !== index + 1 ||
        typeof k.executionId !== 'string' || !k.executionId.trim() || seen.has(k.executionId) ||
        !safeInteger(k.generation) || k.generation <= 0 || k.generation > q.generation) return false;
    seen.add(k.executionId);
    if (aliases[visible] === k.executionId) visible++;
  }
  return visible === aliases.length;
}

/** Body revision, usage revision and queue version are independent clocks.
 * @type {typeof import('./taskEvidence.js').verifiedPhase} */
export function verifiedPhase(a, b, q) {
  if (!q) return false;
  const head = q.items?.[0], link = b.phaseLink;
  const suffix=a.viewRevision % 1_000_000;
  if (!safeInteger(a.viewRevision) || suffix <= 0 || !safeInteger(b.viewRevision) ||
      !safeInteger(b.phaseVersion) || b.phaseVersion <= (a.phaseVersion ?? 0) || b.phaseVersion !== q.version ||
      !q.paused || q.queueId !== a.queueId || head?.itemId !== a.itemId || head.displayAnchor !== a.anchorId ||
      !safeInteger(head.displayTurn) || head.displayTurn < 1 || head.displayTurn > 1_000_000 ||
      a.projectId !== b.projectId || a.queueId !== b.queueId || a.itemId !== b.itemId || a.anchorId !== b.anchorId ||
      b.viewRevision % 1_000_000 !== 999_999) return false;
  const waiting = head.state === 'waiting' && head.executionId == null && b.phase === 'paused';
  const same = a.viewRevision === b.viewRevision;
  const links = q.keptSteps ?? (q.keptStep ? [q.keptStep] : []);
  if (!Array.isArray(links) || links.length > 4096 || (q.keptSteps !== undefined && !links.length)) return false;
  const ids = new Set();
  let priorTurn = 0;
  for (const entry of links) {
    if (entry?.format !== 1 || Object.keys(entry).length !== 4 || !safeInteger(entry.generation) ||
        entry.generation <= 0 || !safeInteger(q.generation) || entry.generation > q.generation ||
        !safeInteger(entry.turn) || entry.turn <= priorTurn || entry.turn > head.displayTurn ||
        typeof entry.executionId !== 'string' || !entry.executionId.trim() || ids.has(entry.executionId)) return false;
    ids.add(entry.executionId);
    priorTurn = entry.turn;
  }
  const last = links.at(-1), single = q.keptStep;
  if (single && (single.format !== 1 || single.generation !== q.generation || single.turn !== head.displayTurn ||
      last?.executionId !== single.executionId || last.turn !== single.turn || last.generation !== single.generation)) return false;
  const k = links.find(entry => entry.turn === Math.floor(a.viewRevision / 1_000_000));
  // Only the original execution can settle a retained local suffix. The
  // durable predecessor supplies its link but never replaces the live body.
  if (waiting && a.phase === 'review' && !a.phaseLink && k && q.paused === 'manual' &&
      (q.keptSteps || k.turn===head.displayTurn) && k.executionId === a.executionAliases.at(-1)) {
    if (same) {
      // A retained, saved turn may also be the last visible predecessor of
      // a later missing reply. Both identities must be proven independently.
      const successor = !link || (link.format === 1 && link.turn > k.turn && link.turn === head.displayTurn &&
        last?.turn === link.turn && last.generation === link.generation && last.executionId === link.executionId &&
        !a.executionAliases.includes(link.executionId));
      return successor && a.executionAliases.length === b.executionAliases.length &&
        a.executionAliases.every((id,i) => id === b.executionAliases[i]);
    }
    return b.viewRevision < a.viewRevision && link?.format === 1 && link.turn === k.turn &&
      link.generation === k.generation && link.executionId === k.executionId &&
      b.executionAliases.length > 0 && b.executionAliases.length < a.executionAliases.length &&
      b.executionAliases.every((id,i) => id === a.executionAliases[i]);
  }
  if (!same || suffix!==999_999) return false;
  if (!link) return waiting && a.phase === 'betweenSteps' && head.displayTurn * 1_000_000 + 999_999 === a.viewRevision;
  if (link.format !== 1 || !link.executionId || a.executionAliases.includes(link.executionId) ||
      !safeInteger(link.generation) || link.generation <= 0 ||
      !safeInteger(link.turn) || link.turn !== head.displayTurn || link.turn * 1_000_000 <= a.viewRevision) return false;
  if (a.phase === 'betweenSteps') {
    // Both the successor's unknown state and its explicit keep can land
    // between polls. Only the verified current keep can skip that review.
    if (waiting) return q.paused === 'manual' && last?.executionId === link.executionId &&
      last.generation === link.generation && last.turn === link.turn;
    return b.phase === 'review' && link.generation === q.generation &&
      head.state === 'unknown' && head.executionId === link.executionId;
  }
  // A pre-list renderer can also have a previously verified native successor.
  // If a list is present it must corroborate that exact original generation.
  const prior = a.phaseLink;
  const confirmed = last ? last.executionId === link.executionId && last.generation === link.generation && last.turn === link.turn
    : link.generation === q.generation;
  return waiting && q.paused === 'manual' && confirmed && a.phase === 'review' && prior?.executionId === link.executionId &&
    prior.generation === link.generation && prior.turn === link.turn;
}
