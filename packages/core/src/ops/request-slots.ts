import type { Db } from "../db/index.ts";
import { conflict } from "../errors.ts";

type Destination = { db: Db; ownerId: string; requestId: string };
type Slot = {
  /** Store the value in the supplied transaction. Scope it to the owner. */
  write(destination: Destination, value: string): Promise<void>;
  /** Remove this delivery only. A newer write may have replaced it. */
  revoke(destination: Destination): Promise<void>;
};

const slots = new Map<string, Slot>();

/** Trusted server integrations only. Callbacks must keep values out of logs and audit rows. */
export function registerRequestSlot(name: string, slot: Slot) {
  if (slots.has(name)) throw new Error("Request slot already registered.");
  slots.set(name, slot);
}

export function requestSlot(name: string) {
  const slot = slots.get(name);
  if (!slot) conflict("This credential destination is unavailable.");
  return slot;
}
