/** Run with a separately provisioned eval key. The AI ledger caps the run at $0.15. */
import { classifyRequestReply, createAgentModel } from "../src/agent/index.ts";
import { workspaceSettings } from "../src/ai/models.ts";
import * as schema from "../src/db/schema.ts";
import { createTestDb } from "../src/db/testing.ts";

if (!process.env.ANTHROPIC_API_KEY) {
  console.log("Skipped: no eval key in the environment.");
} else {
  const database = await createTestDb();
  try {
    await workspaceSettings(database.db);
    await database.db
      .update(schema.workspaceSetting)
      .set({ aiBudgetCents: 15 });
    const model = createAgentModel(database.db);
    const question = {
      question: "Where should I deploy this test build?",
      options: ["Use staging", "Skip the deployment"],
      recommended: "Use staging",
    };
    const separate = await classifyRequestReply(
      model,
      {
        ...question,
        reply: "Which environment do you mean",
      },
      15_000,
    );
    const settle = await classifyRequestReply(
      model,
      {
        ...question,
        reply: "Use staging, okay?",
      },
      15_000,
    );
    if (separate.kind !== "follow_up" || settle.kind !== "answer") {
      throw new Error("The punctuation contrast was classified incorrectly.");
    }
  } finally {
    await database.close();
  }
}
