import type { OpOutput } from "@zack/core";

export type InboxItem = OpOutput<"inbox.list">[number];
export type InboxKind = InboxItem["kind"];
