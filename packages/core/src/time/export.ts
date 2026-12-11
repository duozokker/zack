import { type Language, t } from "@zack/i18n";
import { z } from "zod";
import { validation } from "../errors.ts";
import { saveAuditedFile } from "../files.ts";
import { languageOfActor } from "../language.ts";
import { defineOp } from "../ops/define.ts";
import { recordId } from "../ops/fields.ts";
import { isTimeOwner, settings } from "./access.ts";
import { dayAt, spanEnd, timezone } from "./calendar.ts";
import { calculations, invoiceFigures, queryEntries } from "./entries.ts";
import { buildReport, groupBy, reportFields } from "./report.ts";
import { period } from "./workflow.ts";

type Cell = string | number | { value: number; format: string };
export type Table = {
  columns: string[];
  rows: { cells: Cell[]; strong?: boolean }[];
  widths?: number[];
};
export type Sheet = {
  title: string;
  language?: Language;
  proof?: boolean;
  header?: string[];
  table: Table;
  signature?: string[];
};
const number = (value: number, format = "0.00") => ({ value, format });
const german = new Intl.NumberFormat("de-DE", {
  minimumFractionDigits: 2,
  maximumFractionDigits: 2,
});
const pad = (n: number) => String(n).padStart(2, "0");
const hms = (seconds: number) =>
  `${pad(Math.floor(seconds / 3600))}:${pad(Math.floor(seconds / 60) % 60)}:${pad(seconds % 60)}`;
const decimal = (n: number) => Number(n.toFixed(8));
const localTime = (at: number, zone: string) =>
  new Intl.DateTimeFormat("en-GB", {
    timeZone: zone,
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
    hourCycle: "h23",
  }).format(at);
const shortDate = (date: string, language: Language) =>
  date
    .slice(0, 10)
    .split("-")
    .reverse()
    .join(language === "de" ? "." : "/");

function csvCell(cell: Cell) {
  let text = typeof cell === "object" ? String(cell.value) : String(cell);
  // Spreadsheet clients must import user-controlled descriptions and names as text.
  if (typeof cell === "string" && /^[\s\uFEFF]*[=+@-]|^[\t\r\n]/.test(text))
    text = `'${text}`;
  return /[",\r\n]/.test(text) ? `"${text.replaceAll('"', '""')}"` : text;
}
export function csv(sheet: Sheet, germanNumbers = false) {
  if (!germanNumbers)
    return `${[
      sheet.table.columns,
      ...sheet.table.rows.map(({ cells }) => cells),
    ]
      .map((row) => row.map(csvCell).join(","))
      .join("\r\n")}\r\n`;
  const values = (cells: Cell[]) =>
    cells
      .map((cell) => {
        const value =
          typeof cell === "object" ? german.format(cell.value) : cell;
        const escaped = csvCell(value);
        return escaped.includes(";") && !escaped.startsWith('"')
          ? `"${escaped}"`
          : escaped;
      })
      .join(";");
  return `${[
    values([sheet.title]),
    ...(sheet.header ?? []).map((text) => values([text])),
    "",
    values(sheet.table.columns),
    ...sheet.table.rows.map(({ cells }) => values(cells)),
    "",
    ...(sheet.signature ?? []).map((text) => values([text])),
  ].join("\r\n")}\r\n`;
}
const mimeByFormat = {
  csv: "text/csv; charset=utf-8",
  xlsx: "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
  pdf: "application/pdf",
} as const;

export const timeExport = defineOp({
  name: "time.export",
  mcp: "code-only",
  kind: "write",
  summary: "Generate a downloadable time report or invoice attachment.",
  input: z.strictObject({
    ...reportFields,
    from: reportFields.from.optional(),
    to: reportFields.to.optional(),
    invoiceRef: z
      .string()
      .trim()
      .min(1)
      .max(120)
      .optional()
      .describe("Export exactly the entries of this invoice."),
    ids: z
      .array(recordId)
      .min(1)
      .max(500)
      .optional()
      .describe("Export exactly these finished entry UUIDs."),
    kind: z
      .enum(["detailed", "summary", "leistungsnachweis"])
      .describe("Report layout."),
    format: z.enum(["csv", "xlsx", "pdf"]).describe("File format."),
    showAmounts: z.boolean().optional().describe("Show money where permitted."),
    showTimes: z
      .boolean()
      .optional()
      .describe("Show start and end times on the invoice attachment."),
    ref: z
      .string()
      .trim()
      .min(1)
      .max(120)
      .optional()
      .describe("Invoice reference to print on the attachment."),
    groupBy: groupBy
      .optional()
      .describe(
        "Grouping for summary exports. Defaults to project then person.",
      ),
  }),
  async handler(
    ctx,
    {
      kind,
      format,
      from,
      to,
      showAmounts,
      showTimes = true,
      ref,
      invoiceRef,
      ids,
      groupBy,
      rounding,
      ...filters
    },
  ) {
    const config = await settings(ctx);
    const zone = timezone(ctx);
    const owner = await isTimeOwner(ctx);
    const money = (showAmounts ?? true) && owner;
    if (ids && invoiceRef)
      validation("Choose either entry IDs or an invoice reference.");
    const exact = Boolean(ids || invoiceRef);
    if (
      exact &&
      (from ||
        to ||
        Object.values(filters).some((value) => value !== undefined))
    )
      validation("Use an exact selection without dates or other filters.");
    if (!exact && (!from || !to))
      validation("Pass both dates, entry IDs or an invoice reference.");
    const given = from && to ? period(ctx, from, to) : undefined;
    const dataset = await queryEntries(
      ctx,
      exact
        ? {
            invoiceRef,
            entryIds: ids,
            onlyFinished: true,
          }
        : {
            ...given,
            ...filters,
            onlyFinished: true,
            billable:
              filters.billable ??
              (kind === "leistungsnachweis" ? true : undefined),
          },
    );
    if (
      exact &&
      (!dataset.length || (ids && new Set(ids).size !== dataset.length))
    )
      validation("Choose an existing invoice or finished entries.");
    const bounds =
      given ??
      dataset.reduce(
        (range, { entry }) => ({
          start: Math.min(range.start, Date.parse(entry.startedAt)),
          end: Math.max(range.end, spanEnd(entry, ctx.now)),
        }),
        { start: Infinity, end: -Infinity },
      );
    const printedRef = ref ?? invoiceRef;
    // An exact selection is an invoice: its amounts are the invoice's lines.
    const shares = exact
      ? invoiceFigures(ctx, config, dataset).byEntry
      : undefined;
    const data = dataset
      .map((row) => {
        const start = Math.max(bounds.start, Date.parse(row.entry.startedAt));
        const end = Math.min(bounds.end, spanEnd(row.entry, ctx.now));
        const figures = calculations(ctx, config, row, rounding, start, end);
        const share =
          rounding === false ? undefined : shares?.get(row.entry.id);
        return {
          row,
          start,
          end,
          ...figures,
          ...(share ? { amountCents: share.amountCents } : {}),
        };
      })
      .filter(({ end, start }) => end > start);
    const language: Language =
      format === "csv" ? "de" : await languageOfActor(ctx.db, ctx.actor);
    const differs = data.some((row) => row.roundedSeconds !== row.seconds);
    const currency = config.currency;
    const metadata = [
      t(language, "serverErrors.exportPeriod", {
        from: shortDate(dayAt(bounds.start, zone), language),
        to: shortDate(dayAt(bounds.end - 1, zone), language),
      }),
    ];
    let sheet: Sheet;
    if (kind === "detailed") {
      sheet = {
        title: t(language, "serverErrors.exportDetailedTitle"),
        language,
        header: metadata,
        table: {
          columns: [
            "Project",
            "Client",
            "Description",
            "Task",
            "User",
            ...(owner ? ["Email"] : []),
            "Tags",
            "Billable",
            "Start Date",
            "Start Time",
            "End Date",
            "End Time",
            "Duration (h)",
            "Duration (decimal)",
            ...(money
              ? [`Billable Rate (${currency})`, `Billable Amount (${currency})`]
              : []),
            "Task number",
            "Invoice",
            "Week state",
            ...(differs
              ? ["Billed Duration (h)", "Billed Duration (decimal)"]
              : []),
          ],
          rows: [...data]
            .reverse()
            .map(
              ({ row, start, end, seconds, roundedSeconds, amountCents }) => ({
                cells: [
                  row.project?.name ?? "",
                  row.client?.name ?? "",
                  row.entry.description,
                  row.task?.title ?? "",
                  row.person.name,
                  ...(owner ? [row.email ?? ""] : []),
                  row.entry.tags.join(", "),
                  row.entry.billable ? "Yes" : "No",
                  dayAt(start, zone),
                  localTime(start, zone),
                  dayAt(end, zone),
                  localTime(end, zone),
                  hms(seconds),
                  number(decimal(seconds / 3600), "0.0000"),
                  ...(money
                    ? [
                        row.entry.rateCents === null
                          ? ""
                          : number(row.entry.rateCents / 100),
                        number(amountCents / 100),
                      ]
                    : []),
                  row.task ? `Z-${row.task.num}` : "",
                  row.entry.invoiceRef ?? "",
                  row.week?.state ?? "open",
                  ...(differs
                    ? [
                        hms(roundedSeconds),
                        number(decimal(roundedSeconds / 3600), "0.0000"),
                      ]
                    : []),
                ],
              }),
            ),
        },
      };
    } else if (kind === "summary") {
      const report = await buildReport(
        ctx,
        config,
        dataset,
        bounds,
        groupBy ?? ["project", "person"],
        money,
        rounding,
      );
      const flatten = (rows: typeof report.rows, depth = 0): Table["rows"] =>
        rows.flatMap((row) => [
          {
            cells: values(`${"  ".repeat(depth)}${row.label}`, row),
            strong: row.rows.length > 0,
          },
          ...flatten(row.rows, depth + 1),
        ]);
      const values = (label: string, row: typeof report.totals): Cell[] => [
        label,
        number(decimal(row.seconds / 3600)),
        number(decimal(row.billableSeconds / 3600)),
        ...(differs ? [number(decimal(row.roundedSeconds / 3600))] : []),
        row.entryCount,
        ...(money
          ? [
              number((row.amountCents ?? 0) / 100),
              number((row.costCents ?? 0) / 100),
            ]
          : []),
      ];
      sheet = {
        title: t(language, "serverErrors.exportSummaryTitle"),
        language,
        header: metadata,
        table: {
          columns: [
            t(language, "serverErrors.exportColGroup"),
            t(language, "serverErrors.exportColHours"),
            t(language, "serverErrors.exportColBillableHours"),
            ...(differs
              ? [t(language, "serverErrors.exportColRoundedHours")]
              : []),
            t(language, "serverErrors.exportColEntries"),
            ...(money
              ? [
                  t(language, "serverErrors.exportColAmount", { currency }),
                  t(language, "serverErrors.exportColCost", { currency }),
                ]
              : []),
          ],
          rows: [
            ...flatten(report.rows),
            {
              cells: values(
                t(language, "serverErrors.exportGrandTotal"),
                report.totals,
              ),
              strong: true,
            },
          ],
        },
      };
    } else {
      const sortLocale = language === "de" ? "de" : "en";
      const sorted = data.sort(
        (a, b) =>
          (a.row.project?.name ?? "").localeCompare(
            b.row.project?.name ?? "",
            sortLocale,
          ) ||
          (a.row.project?.id ?? "").localeCompare(b.row.project?.id ?? "") ||
          a.row.person.name.localeCompare(b.row.person.name, sortLocale) ||
          a.row.person.id.localeCompare(b.row.person.id) ||
          a.start - b.start,
      );
      const clients = new Map(
        data.flatMap(({ row }) =>
          row.client ? [[row.client.id, row.client] as const] : [],
        ),
      );
      const projects = [
        ...new Set(data.flatMap(({ row }) => row.project?.name ?? [])),
      ];
      const columns = [
        t(language, "serverErrors.exportColDate"),
        t(language, "serverErrors.exportColPerson"),
        t(language, "serverErrors.exportColActivity"),
        ...(showTimes ? [t(language, "serverErrors.exportColFromTo")] : []),
        t(language, "serverErrors.exportColHours"),
        ...(differs ? [t(language, "serverErrors.exportColBilled")] : []),
        ...(money
          ? [
              t(language, "serverErrors.exportColRate", { currency }),
              t(language, "serverErrors.exportColAmount", { currency }),
            ]
          : []),
      ];
      const rows: Table["rows"] = [];
      const sums = (label: string, lines: typeof data) => {
        const total = lines.reduce(
          (acc, line) => ({
            seconds: acc.seconds + line.seconds,
            rounded: acc.rounded + line.roundedSeconds,
            amount: acc.amount + line.amountCents,
          }),
          { seconds: 0, rounded: 0, amount: 0 },
        );
        rows.push({
          strong: true,
          cells: [
            "",
            "",
            label,
            ...(showTimes ? [""] : []),
            number(total.seconds / 3600),
            ...(differs ? [number(total.rounded / 3600)] : []),
            ...(money ? ["", number(total.amount / 100)] : []),
          ],
        });
      };
      let group: typeof data = [];
      let projectId: string | null | undefined;
      let personId: string | undefined;
      for (const line of sorted) {
        const { row, start, end } = line;
        const project = row.project?.id ?? null;
        if (
          group.length &&
          (project !== projectId || row.person.id !== personId)
        ) {
          sums(
            t(language, "serverErrors.exportPersonSubtotal", {
              name: group[0].row.person.name,
            }),
            group,
          );
          group = [];
        }
        if (project !== projectId)
          rows.push({
            strong: true,
            cells: [
              "",
              "",
              row.project?.name ?? t(language, "serverErrors.exportNoProject"),
            ],
          });
        projectId = project;
        personId = row.person.id;
        group.push(line);
        const first = dayAt(start, zone);
        const last = dayAt(end, zone);
        const times = `${localTime(start, zone).slice(0, 5)}–${localTime(end, zone).slice(0, 5)}${first === last ? "" : ` (${shortDate(last, language)})`}`;
        rows.push({
          cells: [
            shortDate(first, language),
            row.person.name,
            row.entry.description || row.task?.title || "",
            ...(showTimes ? [times] : []),
            number(line.seconds / 3600),
            ...(differs ? [number(line.roundedSeconds / 3600)] : []),
            ...(money
              ? [
                  row.entry.rateCents === null
                    ? ""
                    : number(row.entry.rateCents / 100),
                  number(line.amountCents / 100),
                ]
              : []),
          ],
        });
      }
      if (group.length)
        sums(
          t(language, "serverErrors.exportPersonSubtotal", {
            name: group[0].row.person.name,
          }),
          group,
        );
      sums(t(language, "serverErrors.exportGrandTotal"), sorted);
      sheet = {
        title: t(language, "serverErrors.exportProofTitle"),
        language,
        proof: true,
        header: [
          ...[config.companyName, config.companyAddress].filter(
            (v): v is string => v !== null && v !== "",
          ),
          ...[...clients.values()].map(({ name, address }) =>
            t(language, "serverErrors.exportClient", {
              client: `${name}${address ? `\n${address}` : ""}`,
            }),
          ),
          ...metadata,
          ...(projects.length
            ? [
                t(language, "serverErrors.exportProjects", {
                  projects: projects.join(", "),
                }),
              ]
            : []),
          ...(printedRef
            ? [
                t(language, "serverErrors.exportInvoiceRef", {
                  ref: printedRef,
                }),
              ]
            : []),
        ],
        table: {
          columns,
          rows,
          widths: [
            11,
            19,
            43,
            ...(showTimes ? [17] : []),
            11,
            ...(differs ? [14] : []),
            ...(money ? [12, 12] : []),
          ],
        },
        signature: [
          t(language, "serverErrors.exportSignatureNote"),
          t(language, "serverErrors.exportSignatureDate"),
          "______________________________     ______________________________",
          t(language, "serverErrors.exportSignatureParties"),
        ],
      };
    }
    const text =
      format === "csv" ? csv(sheet, kind === "leistungsnachweis") : undefined;
    const bytes =
      text !== undefined
        ? Buffer.from(text)
        : await (await import("./export-render.ts")).render(
            sheet,
            format === "pdf" ? "pdf" : "xlsx",
            kind === "detailed",
          );
    const file = await saveAuditedFile(ctx, {
      name: `${kind}-${dayAt(bounds.start, zone)}-${dayAt(bounds.end - 1, zone)}.${format}`,
      mime: mimeByFormat[format],
      data: bytes,
      ownerOnly: money || (owner && kind === "detailed"),
    });
    return {
      fileId: file.id,
      name: file.name,
      mime: file.mime,
      size: file.size,
      path: `/api/v1/files/${file.id}`,
      ...(text !== undefined && file.size < 200_000 ? { text } : {}),
    };
  },
});
