import { createHash } from "node:crypto";
import { z } from "zod";
import { validation } from "../errors.ts";
import { slug } from "./fields.ts";
import { actionKind } from "./request-policy.ts";
import { requestText } from "./request-text.ts";

export const approvalPayload = z.strictObject({
  kind: actionKind,
  target: z.string().min(1).max(240),
  values: z
    .array(
      z.strictObject({
        name: slug,
        value: z.union([z.string().max(8000), z.number().safe(), z.boolean()]),
      }),
    )
    .min(1)
    .max(32),
});

export function freezeApproval(input: z.output<typeof approvalPayload>) {
  const { kind, target, values } = approvalPayload.parse(input);
  if (kind !== "run-task" && values.length > 20)
    validation("Use up to 20 exact approval values.");
  const ordered = values.toSorted((a, b) =>
    a.name < b.name ? -1 : a.name > b.name ? 1 : 0,
  );
  if (new Set(ordered.map(({ name }) => name)).size !== ordered.length)
    validation("Use distinct names for the exact approval values.");
  requestText(target);
  for (const { value } of ordered)
    if (typeof value === "string") requestText(value);
  const payload = { kind, target, values: ordered };
  const canonical = JSON.stringify(payload);
  // Ten full human comments can use six JSON bytes per character, plus the
  // instructions, context and checkout fields.
  const budget = kind === "run-task" ? 160_000 : 24_000;
  if (Buffer.byteLength(canonical) > budget)
    validation(
      `Keep the approval within ${budget / 1000} KB. Identify larger artifacts by their content hashes.`,
    );
  return {
    payload,
    fingerprint: createHash("sha256").update(canonical).digest("hex"),
  };
}
