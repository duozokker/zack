import { definePlugin } from "nitro";
import { getRuntime } from "./runtime.server";

export default definePlugin(async (nitro) => {
  if (!process.env.DATABASE_URL && process.env.NODE_ENV !== "production")
    return;
  try {
    const runtime = await getRuntime();
    nitro.hooks.hook("close", () => runtime.close());
  } catch {
    throw new Error(
      "Zack startup failed. Check DATABASE_URL and the migrations directory.",
    );
  }
});
