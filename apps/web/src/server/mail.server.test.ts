import { afterEach, expect, it, vi } from "vitest";

// The real templates render React, whose production build has no JSX dev runtime.
vi.mock("../mail/render", () => ({
  invitationMail: async (input: { url: string }) => ({
    subject: "Invitation",
    html: "",
    text: input.url,
  }),
}));

// Loaded once, as a production server loads it. Each row changes only the
// delivery settings, which the mailer reads for every message.
vi.stubEnv("NODE_ENV", "production");
const { webMailer } = await import("./mail.server");
vi.unstubAllEnvs();

/** The production mailer with exactly the given delivery settings. */
function productionMailer(env: Record<string, string>) {
  for (const name of [
    "RESEND_API_KEY",
    "RESEND_FROM",
    "ZACK_MAIL_LOG",
    "BETTER_AUTH_URL",
  ])
    vi.stubEnv(name, env[name] ?? "");
  return webMailer();
}

const invitation = {
  to: "jonas@example.test",
  language: "en" as const,
  inviter: "Toni Hartwig",
  token: "t0ken",
  idempotencyKey: "invitation-1",
};

afterEach(() => {
  vi.unstubAllEnvs();
  vi.restoreAllMocks();
});

type Outcome = "logged" | "sent" | "refused";

// ZACK_MAIL_LOG logs mail only when the switch is on, no Resend key is set
// and the server's address is a loopback address. Everything else behaves as
// without the switch.
const cases: [string, Record<string, string>, Outcome][] = [
  [
    "switch on, no key, localhost",
    { ZACK_MAIL_LOG: "1", BETTER_AUTH_URL: "http://localhost:3000" },
    "logged",
  ],
  [
    "switch on, no key, 127.0.0.1",
    { ZACK_MAIL_LOG: "1", BETTER_AUTH_URL: "http://127.0.0.1:3000" },
    "logged",
  ],
  [
    "switch on, no key, [::1]",
    { ZACK_MAIL_LOG: "1", BETTER_AUTH_URL: "http://[::1]:3000" },
    "logged",
  ],
  [
    "switch on, no key, public address",
    { ZACK_MAIL_LOG: "1", BETTER_AUTH_URL: "https://zack.example.com" },
    "refused",
  ],
  [
    "switch on, no key, localhost-looking public name",
    { ZACK_MAIL_LOG: "1", BETTER_AUTH_URL: "https://localhost.example.com" },
    "refused",
  ],
  [
    "switch on, key, localhost",
    {
      ZACK_MAIL_LOG: "1",
      BETTER_AUTH_URL: "http://localhost:3000",
      RESEND_API_KEY: "re_test",
      RESEND_FROM: "zack@example.com",
    },
    "sent",
  ],
  [
    "switch on, key, public address",
    {
      ZACK_MAIL_LOG: "1",
      BETTER_AUTH_URL: "https://zack.example.com",
      RESEND_API_KEY: "re_test",
      RESEND_FROM: "zack@example.com",
    },
    "sent",
  ],
  [
    "switch off, no key, localhost",
    { BETTER_AUTH_URL: "http://localhost:3000" },
    "refused",
  ],
  [
    "switch off, key, public address",
    {
      BETTER_AUTH_URL: "https://zack.example.com",
      RESEND_API_KEY: "re_test",
      RESEND_FROM: "zack@example.com",
    },
    "sent",
  ],
];

it.each(cases)("%s: %s", async (_, env, expected) => {
  const log = vi.spyOn(console, "info").mockImplementation(() => {});
  const send = vi
    .spyOn(globalThis, "fetch")
    .mockResolvedValue(new Response("{}", { status: 200 }));
  const mailer = productionMailer(env);
  const outcome: Outcome = await mailer.invitation(invitation).then(
    () => (send.mock.calls.length > 0 ? "sent" : "logged"),
    (error: { code?: string }) => {
      expect(error.code).toBe("ZACK_MAIL_NOT_CONFIGURED");
      return "refused";
    },
  );
  expect(outcome).toBe(expected);
  if (expected === "logged") {
    expect(send).not.toHaveBeenCalled();
    expect(log).toHaveBeenCalledOnce();
    const [line] = log.mock.calls[0] as [string];
    expect(line).toContain("Zack mail to jonas@example.test");
    expect(line).toContain("/willkommen?token=t0ken");
  } else expect(log).not.toHaveBeenCalled();
  if (expected === "sent")
    expect(String(send.mock.calls[0]?.[0])).toBe(
      "https://api.resend.com/emails",
    );
});
