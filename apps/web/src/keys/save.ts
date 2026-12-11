import { type Language, translator } from "@zack/i18n";
import { errorText } from "../lib/api";

/** The steps of one form that went through, by id, with what they did. */
export type Saved = Map<string, string>;
export type Step = { id: string; done: string; run: () => Promise<unknown> };

/**
 * Run the steps of one save in order and remember each that went through,
 * so a retry after a failure continues where it stopped instead of
 * repeating a step that would now conflict (a collection created twice, a
 * name imported twice). A failure says what is saved already.
 */
export async function saveSteps(
  steps: Step[],
  saved: Saved,
  language: Language,
) {
  for (const step of steps) {
    if (saved.has(step.id)) continue;
    try {
      await step.run();
    } catch (failure) {
      const reason =
        failure instanceof Error && !("code" in failure)
          ? failure.message
          : errorText(failure);
      const earlier = steps
        .filter((s) => saved.has(s.id))
        .map((s) => saved.get(s.id));
      throw new Error(
        earlier.length
          ? translator(language)("webKeys.schonErledigt", {
              join: earlier.join(", "),
              reason,
            })
          : reason,
      );
    }
    saved.set(step.id, step.done);
  }
}
