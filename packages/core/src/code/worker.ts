import { parentPort, workerData } from "node:worker_threads";
import { OpError } from "../errors.ts";
import type { CodeCallReply, CodeCatalog } from "./contract.ts";
import { executeCode } from "./sandbox.ts";

async function main() {
  const port = parentPort;
  if (!port) throw new Error("Missing execution port.");
  const {
    code,
    dryRun,
    catalog,
  }: {
    code: string;
    dryRun: boolean;
    catalog: CodeCatalog;
  } = workerData;
  const result = await executeCode(
    code,
    catalog.map(({ namespace, methods }) => ({
      namespace,
      methods: methods.map(({ name, kind }) => ({
        name,
        kind,
        async invoke(input) {
          const response = await new Promise<CodeCallReply>((resolve) => {
            port.once("message", resolve);
            port.postMessage({ operation: `${namespace}.${name}`, input });
          });
          if ("failure" in response)
            throw new OpError(response.failure.code, response.failure.message);
          return response.outcome;
        },
      })),
    })),
    dryRun,
  );
  port.postMessage({ result });
}
void main();
