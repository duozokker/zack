/**
 * A local Google Workspace for dev runs: the Directory, Meet, Drive export
 * and Calendar endpoints Zack calls, in Google's JSON shapes, plus a small
 * control API under /_fake/ to add people, meetings and calendar events.
 *
 *   bun scripts/fake-google.ts            # port 4360
 *   ZACK_GOOGLE_API_BASE=http://127.0.0.1:4360 (dev server only; ignored in production)
 *
 * Only binds to 127.0.0.1.
 */
import { FakeGoogleWorkspace } from "../packages/core/src/meetings/fake-google.ts";

const port = Number(process.env.FAKE_GOOGLE_PORT ?? 4360);
const google = new FakeGoogleWorkspace(
  process.env.FAKE_GOOGLE_DOMAIN ?? "example.test",
);

async function control(path: string, request: Request) {
  const body = request.method === "POST" ? await request.json() : {};
  switch (path) {
    case "/_fake/trust":
      google.trust(String(body.pem));
      return {};
    case "/_fake/user":
      return google.addUser(String(body.email), String(body.name));
    case "/_fake/meeting":
      return { name: google.addMeeting(body).record.name };
    case "/_fake/artifact": {
      const meeting = google.meetings.find(
        (item) => item.record.name === body.record,
      );
      const artifact =
        body.kind === "notes" ? meeting?.notes : meeting?.transcript;
      if (!artifact) return { error: "not found" };
      artifact.state = String(body.state ?? "FILE_GENERATED");
      return {};
    }
    case "/_fake/notes": {
      // Gemini notes that appear after the meeting was already processed.
      const meeting = google.meetings.find(
        (item) => item.record.name === body.record,
      );
      if (!meeting) return { error: "not found" };
      meeting.notes = {
        state: "FILE_GENERATED",
        document: `late-${meeting.record.name.split("/")[1]}`,
        text: String(body.text),
      };
      return {};
    }
    case "/_fake/event":
      google.addEvent(String(body.owner), body.event);
      return {};
    case "/_fake/state":
      return {
        patched: google.patched,
        calls: google.calls.length,
        meetings: google.meetings.length,
      };
    default:
      return undefined;
  }
}

Bun.serve({
  hostname: "127.0.0.1",
  port,
  async fetch(request) {
    const path = new URL(request.url).pathname;
    if (path.startsWith("/_fake/")) {
      const result = await control(path, request);
      return result
        ? Response.json(result)
        : new Response("Not found", { status: 404 });
    }
    return google.handle(request);
  },
});
console.log(`Fake Google Workspace on http://127.0.0.1:${port}`);
