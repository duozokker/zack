import type { Access } from "@zack/core/access";
import type { PlainKey } from "@zack/i18n";

/** Message keys for the three agent connection access levels. */
export const accessLevelKey: Record<
  Access,
  { title: PlainKey; detail: PlainKey }
> = {
  read: {
    title: "webAccess.levelReadTitle",
    detail: "webAccess.levelReadDetail",
  },
  work: {
    title: "webAccess.levelWorkTitle",
    detail: "webAccess.levelWorkDetail",
  },
  admin: {
    title: "webAccess.levelAdminTitle",
    detail: "webAccess.levelAdminDetail",
  },
};
