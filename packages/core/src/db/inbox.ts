import { and, eq, inArray, isNull, ne, notInArray, or } from "drizzle-orm";
import type { AreaState } from "../area-definitions.ts";
import { visibleInboxRecord } from "./record-areas.ts";
import * as s from "./schema.ts";

export function visibleInboxAreas(areas: AreaState) {
  return visibleInboxRecord(areas, (field) => s.inboxItem[field]);
}

// A revert can reopen the inbox row without changing its task or suggestion.
export function visibleInboxItems(includeIdeas = false) {
  return and(
    or(
      eq(s.inboxItem.kind, "request"),
      isNull(s.task.id),
      inArray(s.inboxItem.kind, [
        "time_reminder",
        "time_runaway",
        "time_budget",
      ]),
      notInArray(s.task.status, ["trash", "done"]),
    ),
    or(ne(s.inboxItem.kind, "suggestion"), isNull(s.comment.resolvedAt)),
    ...(includeIdeas
      ? [
          or(
            ne(s.inboxItem.kind, "experiment_due"),
            and(eq(s.experiment.state, "laeuft"), isNull(s.idea.archivedAt)),
          ),
          or(
            ne(s.inboxItem.kind, "idea_revisit"),
            and(eq(s.idea.stage, "geparkt"), isNull(s.idea.archivedAt)),
          ),
          or(
            ne(s.inboxItem.kind, "idea_draft"),
            and(eq(s.idea.draft, true), isNull(s.idea.archivedAt)),
          ),
          or(
            ne(s.inboxItem.kind, "idea_suggestion"),
            isNull(s.ideaComment.resolvedAt),
          ),
        ]
      : []),
  );
}
