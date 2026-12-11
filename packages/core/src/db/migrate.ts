import { createDb } from "./index.ts";

const url = process.env.DATABASE_URL;
if (!url) throw new Error("DATABASE_URL is required.");
const connection = createDb(url);
try {
  await connection.migrate();
} finally {
  await connection.close();
}
