import { expect, it, vi } from "vitest";
import { invoke } from "./client.ts";
import { getCredential } from "./secrets.ts";

vi.mock("./client.ts", () => ({ invoke: vi.fn() }));

const credentials = { token: "local-fixture", url: "http://localhost" };
const ref = "secret://730c3964-72e8-47d7-af09-6d506f6e8dde";

it("rejects NUL in an environment credential without including its value in the error", async () => {
  const marker = crypto.randomUUID();
  vi.mocked(invoke).mockResolvedValueOnce({ value: `\0${marker}` });
  const result = await getCredential(credentials, [
    ref,
    "--env",
    "PROOF_VALUE",
    "--",
    process.execPath,
  ]).then(
    () => null,
    (error: Error) => ({
      disclosed: error.message.includes(marker),
      fixed:
        error.message ===
        "A credential containing NUL cannot be delivered through the environment.",
    }),
  );
  expect(result).toEqual({ disclosed: false, fixed: true });
});

it("uses a fixed error if a credential recipient cannot start", async () => {
  const program = `nonexistent-zack-program-${crypto.randomUUID()}`;
  vi.mocked(invoke).mockResolvedValueOnce({ value: crypto.randomUUID() });
  await expect(
    getCredential(credentials, [ref, "--env", "PROOF_VALUE", "--", program]),
  ).rejects.toThrow(/^Could not launch the command for credential delivery\.$/);
});
