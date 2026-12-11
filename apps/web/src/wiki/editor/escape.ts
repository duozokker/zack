/**
 * Escapes plain text for Markdown, but only where a character would
 * otherwise change meaning. Agents read what people write, so `snake_case`,
 * `a < b`, `AT&T` and `[intern]` stay as they were typed. The serializer
 * checks the result by parsing it again and falls back to escaping every
 * special character when this is ever not enough.
 */

/** Inside the text a neighbour is known; at its ends a mark delimiter may follow. */
const space = (char: string | undefined) =>
  char !== undefined && /\s/.test(char);
const word = (char: string | undefined) =>
  char !== undefined && /[\p{L}\p{N}]/u.test(char);
const punctuation = (char: string | undefined) =>
  char !== undefined && /[!-/:-@[-`{-~]/.test(char);

/** Escapes what only matters at the start of a line (block syntax). */
function escapeLineStart(text: string) {
  // Thematic break or setext underline: `---`, `* * *`, `___`, `===`.
  if (/^ {0,3}([-*_=])( *\1){2,} *$/.test(text))
    return text.replace(/^( {0,3})(.)/, "$1\\$2");
  return text
    .replace(/^( {0,3})(#{1,6})(?=\s|$)/, "$1\\$2")
    .replace(/^( {0,3})([>+-])(?=\s|$)/, "$1\\$2")
    .replace(/^( {0,3})>/, "$1\\>")
    .replace(/^( {0,3}\d{1,9})([.)])(?=\s|$)/, "$1\\$2");
}

/**
 * @param lineStart the text begins a line (start of a block or after a
 *   line break), where `#`, `>`, `-`, `1.` would start a block.
 */
export function escapeText(text: string, lineStart: boolean) {
  let out = "";
  let openBracket = 0;
  for (let i = 0; i < text.length; i++) {
    const char = text[i];
    const prev = text[i - 1];
    const next = text[i + 1];
    switch (char) {
      case "\\":
        out += punctuation(next) || next === undefined ? "\\\\" : char;
        break;
      case "`":
        out += "\\`";
        break;
      case "*":
        out += space(prev) && space(next) ? char : "\\*";
        break;
      case "_":
        out +=
          (word(prev) && word(next)) || (space(prev) && space(next))
            ? char
            : "\\_";
        break;
      case "~":
        out += space(prev) && space(next) ? char : "\\~";
        break;
      case "=": {
        const edge = i === 0 || i === text.length - 1;
        out += edge || next === "=" || prev === "=" ? "\\=" : char;
        break;
      }
      case "[": {
        const close = text.indexOf("]", i + 1);
        const after = close >= 0 ? text[close + 1] : undefined;
        const task = lineStart && i === 0 && /^\[[ xX]?\](?=\s|$)/.test(text);
        if (
          task ||
          (close >= 0 && (after === "(" || after === "[" || after === ":"))
        ) {
          openBracket++;
          out += "\\[";
        } else out += char;
        break;
      }
      case "]":
        if (openBracket > 0) {
          openBracket--;
          out += "\\]";
        } else out += char;
        break;
      case "<":
        out += next !== undefined && /[A-Za-z/!?]/.test(next) ? "&lt;" : char;
        break;
      case "&":
        // Only these are read back as characters; `&copy;` stays as written.
        out += /^&(?:#\d{1,7}|#[xX][0-9a-fA-F]{1,6}|lt|gt|quot|amp);/.test(
          text.slice(i),
        )
          ? "&amp;"
          : char;
        break;
      default:
        out += char;
    }
  }
  return lineStart ? escapeLineStart(out) : out;
}
