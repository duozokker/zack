const assert = require("node:assert/strict");
const { chromium } = require(process.env.PW ?? "playwright");

async function main() {
  const origin =
    process.env.ZACK_URL ||
    process.env.BETTER_AUTH_URL ||
    "http://localhost:4321";
  assert.match(new URL(origin).hostname, /^(localhost|127\.0\.0\.1)$/);
  const otp = process.env.ZACK_DEV_OTP;
  assert.ok(otp, "Set ZACK_DEV_OTP to the running server's local dev code.");
  const browser = await chromium.launch({ channel: "chromium" });
  try {
    const context = await browser.newContext({
      permissions: ["notifications"],
      serviceWorkers: "allow",
    });
    const post = async (path, data) => {
      const response = await context.request.post(`${origin}${path}`, {
        headers: { origin },
        data,
      });
      assert.ok(response.ok(), `${path} returned ${response.status()}`);
      return response.json();
    };
    const email = process.env.ZACK_SMOKE_EMAIL || "toni@example.test";
    await post("/api/auth/email-otp/send-verification-otp", {
      email,
      type: "sign-in",
    });
    await post("/api/auth/sign-in/email-otp", { email, otp });
    const title = "Web Push Service-Worker-Probe";
    const task = await post("/api/v1/op/task.create", { title });

    const page = await context.newPage();
    await page.goto(`${origin}/inbox`);
    await page.evaluate(() =>
      navigator.serviceWorker.ready.then(() => undefined),
    );
    const [worker] = context.serviceWorkers();
    assert.equal(worker.url(), `${origin}/sw.js`);
    const url = `${origin}/inbox?t=${task.data.num}`;

    const push = (messages) =>
      worker.evaluate(
        async ({ url, messages }) => {
          const tag = "zack-worker-proof";
          for (const body of messages) {
            const payload = {
              web_push: 8030,
              notification: {
                title: "Testbenachrichtigung",
                body,
                navigate: url,
                tag,
                app_badge: "2",
              },
            };
            const event = new PushEvent("push", {
              data: JSON.stringify(payload),
            });
            let completion;
            // Synthetic events lack the browser's lifetime token. Capture the
            // actual handler work without replacing the worker's notification APIs.
            event.waitUntil = (pending) => {
              completion = pending;
            };
            self.dispatchEvent(event);
            await completion;
          }
          const notifications = await self.registration.getNotifications({
            tag,
          });
          return notifications.map(({ title, body, data, tag }) => ({
            title,
            body,
            data,
            tag,
          }));
        },
        { url, messages },
      );
    const visible = await push(["Erste Nachricht", "Aktualisierte Nachricht"]);
    assert.deepEqual(visible, [
      {
        title: "Testbenachrichtigung",
        body: "Aktualisierte Nachricht",
        data: { url },
        tag: "zack-worker-proof",
      },
    ]);
    console.log(
      "Chromium registered one notification after two same-tag pushes:",
      visible[0].body,
    );

    const clickNotification = () =>
      worker.evaluate(async () => {
        const [notification] = await self.registration.getNotifications({
          tag: "zack-worker-proof",
        });
        const click = new NotificationEvent("notificationclick", {
          notification,
        });
        click.waitUntil = () => {};
        self.dispatchEvent(click);
      });
    await clickNotification();
    await page.waitForURL(url);
    const taskTitle = page.getByText(title, { exact: true }).last();
    await taskTitle.waitFor();
    assert.equal(context.pages().length, 1);
    console.log(
      "Notification click navigated the existing tab to",
      new URL(page.url()).search,
    );

    await page.getByRole("button", { name: "Schließen", exact: true }).click();
    await page.waitForURL(`${origin}/inbox`);
    await taskTitle.waitFor({ state: "hidden" });
    const [clientUrl] = await worker.evaluate(async () =>
      (await self.clients.matchAll({ type: "window" })).map(
        (client) => client.url,
      ),
    );
    console.log(
      "The worker sees this URL after the task panel closes:",
      clientUrl,
    );
    await push(["Aufgabe erneut öffnen"]);
    await clickNotification();
    await page.waitForURL(url, { timeout: 5000 });
    await taskTitle.waitFor();
    assert.equal(context.pages().length, 1);
    console.log(
      "The second click reopened the task after the router closed it.",
    );
  } finally {
    await browser.close();
  }
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
