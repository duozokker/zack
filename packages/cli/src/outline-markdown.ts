export type Node = {
  type: string;
  text?: string;
  attrs?: Record<string, unknown>;
  marks?: { type: string; attrs?: Record<string, unknown> }[];
  content?: Node[];
};

type Resolve = (url: string) => string;

const aliases = (kind: string) =>
  kind.replace(/_([a-z])/g, (_, letter: string) => letter.toUpperCase());
const inlineCode = (value: string) => {
  const ticks = Math.max(
    0,
    ...Array.from(value.matchAll(/`+/g), (match) => match[0].length),
  );
  const fence = "`".repeat(ticks + 1);
  const pad = /^\s|`$|^`|\s$/.test(value) ? " " : "";
  return `${fence}${pad}${value}${pad}${fence}`;
};
const markdownText = (value: string) => value.replace(/[\\`*_[\]<>~]/g, "\\$&");

export function toMarkdown(
  node: Node,
  resolve: Resolve = (url) => url,
): string {
  const render = (node: Node): string => {
    const { attrs = {}, content = [] } = node;
    const attr = (key: string) =>
      typeof attrs[key] === "string" ? attrs[key] : "";
    const children = (separator = "") => content.map(render).join(separator);
    const link = (label: string, url: string, image = false) => {
      const safe =
        url && /^(?:https?:|mailto:|\/[^/]|#|[.\w][^:]*$)/i.test(url)
          ? resolve(url).replace(/[\s()<>\\]/g, (char) =>
              encodeURIComponent(char),
            )
          : "";
      return safe ? `${image ? "!" : ""}[${label}](${safe})` : label;
    };
    switch (aliases(node.type)) {
      case "text": {
        const raw = node.text ?? "";
        let text = markdownText(raw);
        for (const mark of node.marks ?? []) {
          const kind = aliases(mark.type);
          if (kind === "strong" || kind === "bold") text = `**${text}**`;
          if (kind === "em" || kind === "italic") text = `*${text}*`;
          if (kind === "strike" || kind === "strikethrough")
            text = `~~${text}~~`;
          if (kind === "code" || kind === "codeInline") text = inlineCode(raw);
          if (kind === "link" && typeof mark.attrs?.href === "string")
            text = link(text, mark.attrs.href);
        }
        return text;
      }
      case "doc":
        return children("\n\n");
      case "heading": {
        const heading = children().trim();
        return heading
          ? `${"#".repeat(Math.max(1, Math.min(6, Number(attrs.level) || 1)))} ${heading}`
          : "";
      }
      case "paragraph":
        return children();
      case "br":
      case "hardBreak":
        return "  \n";
      case "hr":
      case "horizontalRule":
        return "---";
      case "blockquote":
        return children("\n\n")
          .split("\n")
          .map((line) => `> ${line}`.trimEnd())
          .join("\n");
      case "bulletList":
      case "orderedList":
      case "taskList":
      case "checkboxList": {
        const order = Math.max(1, Number(attrs.order ?? attrs.start) || 1);
        return content
          .map((item, index) => {
            const checkbox = ["checkboxList", "taskList"].includes(
              aliases(node.type),
            );
            const prefix =
              aliases(node.type) === "orderedList"
                ? `${order + index}. `
                : "- ";
            const rendered = render(item);
            if (!rendered.trim()) return "";
            const [first, ...rest] = rendered.split("\n");
            return [
              prefix +
                (checkbox
                  ? item.attrs?.checked === true
                    ? "[x] "
                    : "[ ] "
                  : "") +
                first,
              ...rest.map((line) =>
                line ? " ".repeat(prefix.length) + line : "",
              ),
            ].join("\n");
          })
          .join("\n");
      }
      case "listItem":
      case "taskItem":
      case "checkboxItem":
        return children("\n");
      case "codeBlock": {
        const value = content.map((child) => child.text ?? "\n").join("");
        const longest = Math.max(
          2,
          ...Array.from(value.matchAll(/`+/g), (match) => match[0].length),
        );
        const fence = "`".repeat(longest + 1);
        return `${fence}${attr("language").replace(/[^\w+-]/g, "")}\n${value}\n${fence}`;
      }
      case "table": {
        const rows = content.map((row) =>
          (row.content ?? []).map((cell) =>
            (cell.content ?? [])
              .map(render)
              .join("<br>")
              .replace(/(?<!\\)\|/g, "\\|")
              .replace(/\n/g, "<br>"),
          ),
        );
        if (!rows.length) return "";
        const width = Math.max(...rows.map((row) => row.length));
        if (!width) return "";
        const row = (cells: string[]) =>
          `| ${Array.from({ length: width }, (_, index) => cells[index] ?? "").join(" | ")} |`;
        return [
          row(rows[0]),
          row(Array.from({ length: width }, () => "---")),
          ...rows.slice(1).map(row),
        ].join("\n");
      }
      case "image":
        return link(
          markdownText(attr("alt") || attr("title") || "Image"),
          attr("src"),
          true,
        );
      case "attachment":
        return link(markdownText(attr("title") || "Attachment"), attr("href"));
      case "mention": {
        const label =
          attr("label") ||
          attr("title") ||
          attr("name") ||
          attr("modelId") ||
          attr("id") ||
          "Mention";
        const user = !attr("type") || attr("type") === "user";
        return markdownText(
          user && !label.startsWith("@") ? `@${label}` : label,
        );
      }
      default:
        return children();
    }
  };
  return render(node).trim();
}

export const removed = "[entfernt: Zugangsdaten]";
const secretField =
  /(?<![\w])(?:client[_ .-]*secret|api[_ .-]*key|(?:access|refresh|auth|bearer)[_ .-]*token|password|passwort|credentials?|zugangsdaten|private[_ .-]*key|kennwort)\b/i;
const labeled =
  /\b(?:secret|key|token|passwort|password|value)["'`*\\_\s]*[:=]\s*["'`*\\_]*([^\s"'`<>]+)/i;
const explicitAssignment =
  /(?<![\w])(?:client[_ .-]*secret|api[_ .-]*key|(?:access|refresh|auth|bearer)[_ .-]*token|password|passwort|credentials?|zugangsdaten|private[_ .-]*key|kennwort)["'`*\s]*[:=]\s*["'`*]*\S/i;
const tokenAssignment =
  /^[\s>*#-]*["'`]?token["'`]?\s*[:=]\s*["'`]?[\w+./=-]{4,}["'`]?[;,\s]*$/i;
const credentialCell =
  /\|\s*(?:client[_ .-]*secret|api[_ .-]*key|(?:access[_ .-]*)?token|password|passwort|kennwort)\s*\|\s*[^|\s][^|]*\|/i;
const credentialLabel =
  /^[\s#|>*`-]*(?:(?:client|api|access|refresh|auth|bearer|private)[_ .-]+)?(?:secret|key|token|password|passwort|credentials?|zugangsdaten|kennwort)\s*[:=|*`\s]*$/i;
const recognizable =
  /\b(?:zk_[\w-]{25,}|sk[-_][\w-]{20,}|gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[\w]{25,}|xox[bpors]-[\w-]{10,}|AKIA[A-Z0-9]{16}|eyJ[\w-]{12,}\.eyJ[\w-]{10,}\.[\w-]{8,})\b|\bbearer\s+[-\w./+=]{14,}|\b\w+:\/\/[^\s/@:]+:[^\s/@]+@|[?&](?:access_token|token|api_key|key|signature|sig|x-amz-signature)=[^\s&)]+/i;
const privateKey = /-----BEGIN [^-]*PRIVATE KEY-----/;
const entropy = (value: string) =>
  value.length >= 16 && /^[\w+./=-]+$/.test(value) && new Set(value).size >= 9;

export function redact(text: string) {
  const lines: number[] = [];
  let inKey = false;
  let previousLabel = false;
  const output = text.split(/\r?\n/).map((line, index) => {
    // Undo Markdown escaping only for detection. Preserve original text on safe lines.
    const plain = line.replace(/\\(.)/g, "$1").replace(/\*{2,}|__+/g, "");
    const assignment = plain.match(labeled)?.[1];
    const structural = /^\s*(?:`{3,}\w*)?\s*$/.test(plain);
    const startsKey = privateKey.test(plain);
    const credential =
      inKey ||
      startsKey ||
      recognizable.test(plain) ||
      explicitAssignment.test(plain) ||
      tokenAssignment.test(plain) ||
      credentialCell.test(plain) ||
      (assignment !== undefined &&
        entropy(assignment.replace(/[),;]+$/, ""))) ||
      (secretField.test(plain) &&
        /[:=]/.test(plain) &&
        /[A-Za-z\d][\w+/=-]{15,}/.test(plain)) ||
      (previousLabel &&
        !structural &&
        /^[\s>`*"'-]*[\w+./=-]{4,}[`*"'\s]*$/.test(plain));
    if (startsKey) inKey = true;
    if (/-----END [^-]*PRIVATE KEY-----/.test(plain)) inKey = false;
    if (!structural) previousLabel = !credential && credentialLabel.test(plain);
    if (!credential) return line;
    lines.push(index + 1);
    return removed;
  });
  return { text: output.join("\n"), lines };
}
