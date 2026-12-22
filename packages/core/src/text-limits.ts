// [person, agent]. A person's text is never rejected for its length: the
// interface may hint, the server does not refuse. An agent's cap only stops
// dumps; what good text is lives in the writing rules prime returns. The web
// and desktop forms read the same table, so a form is never stricter than
// the server.
export const textLimits = {
  title: [Infinity, 120],
  body: [Infinity, 800],
  comment: [Infinity, 1500],
  timelineTitle: [Infinity, 120],
  timelineBody: [Infinity, 800],
  status: [Infinity, 600],
  doc: [Infinity, 8000],
  docTitle: [Infinity, Infinity],
  ideaTitle: [140, 140],
  ideaShort: [600, 600],
  ideaNotes: [Infinity, 8000],
  declineReason: [Infinity, 200],
  /** One wiki fact (doc.remember, an imported fact edited in review). */
  fact: [Infinity, 600],
} as const;

/**
 * Caps an operation's schema applies to everyone, a person as much as an
 * agent: names, labels, one-line answers and fields stored in fixed shapes.
 * The schemas read these numbers, and so do the forms that fill them.
 */
export const fieldLimits = {
  /** A slug: a project, a handle, a key collection. */
  slug: 80,
  /** A person's, an agent's or a token's name. */
  displayName: 120,
  projectName: 120,
  clientName: 120,
  invoiceRef: 120,
  answerOption: 120,
  taskTag: 60,
  /** Where a wiki fact comes from: Z-12, meeting:2026-12-08, a URL. */
  factSource: 200,
  /** One line of a task's handover (goal, done, next, where, open). */
  standLine: 300,
  runAnswer: 500,
  agentProfile: 200,
  connectionName: 60,
  keyPurpose: 160,
  keyQuery: 200,
  credential: 8192,
  winSentence: 400,
  linkLabel: 60,
  linkNote: 800,
  assetTitle: 120,
  assetSummary: 240,
  /** Relationship, use and expected effect of a portfolio entry. */
  assetLine: 500,
  assetNotes: 8000,
  crmText: 8000,
  assetQuery: 200,
  metricLabel: 60,
  timeDescription: 600,
  timePhrase: 300,
  timeRejectNote: 600,
  favouriteLabel: 120,
  requestReply: 240,
  /**
   * An agent's answer to another agent (request.deliver result, a reply in
   * a hand-over's thread): room for a real answer with a code excerpt.
   */
  handoffAnswer: 4000,
  requestReturnReason: 300,
  requestStopReason: 240,
  historyQuery: 160,
  /** Words to find in meetings' transcripts, notes and summaries. */
  meetingQuery: 200,
  sourceInstruction: 4000,
  relayBody: 4000,
} as const;

export type TextField = keyof typeof textLimits;
export type LimitedField = TextField | keyof typeof fieldLimits;

/** The most characters the server takes in `field` from this kind of actor. */
export function textLimit(field: LimitedField, kind: "human" | "agent") {
  if (field in fieldLimits)
    return fieldLimits[field as keyof typeof fieldLimits];
  return textLimits[field as TextField][kind === "agent" ? 1 : 0];
}
