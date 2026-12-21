// Structural inputs shared by the desktop bridge and renderer; no native capabilities required.
export type KeptEvidence = { format: 1; executionId: string; generation: number; turn: number };
type EvidenceView = {
  projectId: string; queueId: string; itemId: string; anchorId: string; executionAliases: string[];
  phase: 'running' | 'betweenSteps' | 'paused' | 'review' | 'succeeded' | 'failed' | 'cancelled' | 'cleared';
  viewRevision: number; phaseVersion?: number; phaseLink?: KeptEvidence;
  clearTail?: string[];
  clearGaps?: { format: 1; start: number; entries: { ordinal: number; executionId: string }[] };
};
type EvidenceMessage = {
  taskView: EvidenceView; pending: boolean;
  segments: { kind: string; executionId?: string; modelRequestId?: string; final?: boolean; notice?: boolean; text?: string }[];
};
type EvidenceQueue = {
  queueId: string; version: number; generation?: number; paused: string | null;
  items: { itemId: string; state: string; displayAnchor?: string; displayTurn?: number; executionId?: string | null }[];
  keptSteps?: KeptEvidence[]; keptStep?: KeptEvidence;
};

export function alignedClear(liveAliases: string[], view: EvidenceView, liveRevision?: number): boolean;
export function verifiedClear(old: EvidenceMessage, next: EvidenceMessage): boolean;
export function verifiedLeadingKeeps(message: EvidenceMessage, q: EvidenceQueue): boolean;
export function verifiedPhase(a: EvidenceView, b: EvidenceView, q: EvidenceQueue | undefined): boolean;
