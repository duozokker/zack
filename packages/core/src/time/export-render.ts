import pdfMake from "pdfmake/build/pdfmake.js";
import vfs from "pdfmake/build/vfs_fonts.js";
import type {
  Content,
  TableCell,
  TDocumentDefinitions,
} from "pdfmake/interfaces";
import writeXlsx, { type Row } from "write-excel-file/node";
import type { Sheet } from "./export.ts";

const palette = {
  ink: "#172b40",
  muted: "#42586a",
  strong: "#eaf0f5",
  white: "#ffffff",
};

async function pdf(sheet: Sheet, wide: boolean) {
  const { columns, rows } = sheet.table;
  const header = columns.map((col) => ({
    text: col,
    bold: true,
    color: palette.white,
    fillColor: palette.ink,
  }));
  const body: TableCell[][] = [
    header,
    ...rows.map(({ cells, strong }) =>
      columns.map((_, index): TableCell => {
        const cell = cells[index] ?? "";
        const numeric = typeof cell !== "string";
        return {
          text:
            typeof cell === "object"
              ? cell.value.toLocaleString(
                  sheet.language === "de" ? "de-DE" : "en-GB",
                  {
                    minimumFractionDigits: 2,
                    maximumFractionDigits: 2,
                  },
                )
              : String(cell),
          alignment: numeric ? "right" : "left",
          ...(strong ? { bold: true, fillColor: palette.strong } : {}),
        };
      }),
    ),
  ];
  const content: Content = [
    { text: sheet.title, style: "title" },
    ...(sheet.header ?? []).map(
      (text): Content => ({ text, margin: [0, 0, 0, 5] }),
    ),
    {
      margin: [0, 12, 0, 0],
      layout: {
        hLineWidth: () => 0.4,
        hLineColor: () => "#c9d5df",
        vLineWidth: () => 0,
        paddingLeft: () => 5,
        paddingRight: () => 5,
        paddingTop: () => 5,
        paddingBottom: () => 5,
      },
      table: {
        headerRows: 1,
        dontBreakRows: true,
        widths: columns.map((col, index) =>
          col === "Tätigkeit" || col === "Activity"
            ? "*"
            : sheet.table.widths
              ? (["auto", "auto", "*"][index] ?? "auto")
              : "*",
        ),
        body,
      },
    },
  ];
  if (sheet.signature)
    content.push({
      unbreakable: true,
      margin: [0, 24, 0, 0],
      stack: sheet.signature.map((text, index) => ({
        text,
        margin: [0, index === 1 || index === 2 ? 18 : 0, 0, 0],
      })),
    });
  const doc: TDocumentDefinitions = {
    info: { title: sheet.title },
    pageSize: wide ? "A3" : "A4",
    pageOrientation: wide ? "landscape" : "portrait",
    pageMargins: [38, 38, 38, 50],
    defaultStyle: {
      font: "Roboto",
      fontSize: wide ? 8 : 9,
      color: palette.ink,
    },
    styles: { title: { bold: true, fontSize: 24, margin: [0, 0, 0, 12] } },
    content,
    footer: (page, pages) => ({
      text: `${page} / ${pages}`,
      alignment: "right",
      margin: [38, 12, 38, 0],
      color: palette.muted,
      fontSize: 8,
    }),
  };
  // The precompiled renderer includes fontkit without legacy decorator syntax.
  const font = {
    normal: "Roboto-Regular.ttf",
    bold: "Roboto-Medium.ttf",
    italics: "Roboto-Italic.ttf",
    bolditalics: "Roboto-MediumItalic.ttf",
  };
  const output = pdfMake.createPdf(doc, {}, { Roboto: font }, vfs).getStream();
  return new Promise<Buffer>((resolve, reject) => {
    const chunks: Buffer[] = [];
    output.on("data", (chunk: Buffer) => chunks.push(Buffer.from(chunk)));
    output.on("error", reject);
    output.on("end", () => resolve(Buffer.concat(chunks)));
    output.end();
  });
}

async function xlsx(sheet: Sheet) {
  const { columns, rows, widths } = sheet.table;
  const preamble =
    sheet.header?.length && (sheet.proof || sheet.title === "Leistungsnachweis")
      ? [
          [sheet.title],
          ...sheet.header.flatMap((text) =>
            text.split("\n").map((line) => [line]),
          ),
          [],
        ]
      : [];
  const data: Row[] = [
    ...preamble.map(
      (row, i): Row =>
        row.map((value) => ({
          value,
          fontWeight: i === 0 ? "bold" : undefined,
          columnSpan: columns.length,
        })),
    ),
    columns.map((value) => ({
      value,
      fontWeight: "bold",
      textColor: palette.white,
      backgroundColor: palette.ink,
      wrap: true,
    })),
    ...rows.map(
      ({ cells, strong }): Row =>
        columns.map((_, i) => {
          const cell = cells[i] ?? "";
          return {
            ...(typeof cell === "object" ? cell : { value: cell }),
            ...(strong
              ? { fontWeight: "bold", backgroundColor: palette.strong }
              : {}),
            ...(i === 2 ? { wrap: true } : {}),
          };
        }),
    ),
    ...(sheet.signature
      ? [
          [],
          ...sheet.signature.map(
            (value): Row => [{ value, columnSpan: columns.length }],
          ),
        ]
      : []),
  ];
  return writeXlsx(data, {
    sheet: sheet.title,
    columns: columns.map((label, index) => ({
      width:
        widths?.[index] ??
        Math.max(17, label.length + 2, label === "Description" ? 45 : 0),
    })),
    stickyRowsCount: preamble.length + 1,
  }).toBuffer();
}
export async function render(
  sheet: Sheet,
  format: "pdf" | "xlsx",
  wide: boolean,
) {
  return format === "pdf" ? pdf(sheet, wide) : xlsx(sheet);
}
