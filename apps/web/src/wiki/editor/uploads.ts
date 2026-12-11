import type { Editor, EditorEvents } from "@tiptap/core";
import { errorText } from "../../lib/api";
import { uploadFile } from "../../lib/upload";
import { playSound } from "../../settings/sound";
import { toast } from "../../ui/Toast";
import { blockBoundary, mapThrough } from "./blocks";

/** Images the browser shows from an `octet-stream` download (no SVG). */
const showable = /^image\/(png|jpe?g|gif|webp|avif)$/;

/**
 * Uploads files and inserts them at `pos` in the order given: images as
 * images, everything else as a link to the download. Reports how many
 * uploads are running; a drop sounds once all of its uploads are settled.
 */
export async function insertFiles(
  editor: Editor,
  files: File[],
  pos: number | undefined,
  onBusy: (delta: number) => void,
  dropped = false,
) {
  // Edits made while uploading move the spot: it follows every change,
  // including what plugins append, and is checked again before each insert,
  // so typing in front of it never splits a word. Each file lands after the
  // one before.
  let at = pos;
  const follow = ({
    transaction,
    appendedTransactions,
  }: EditorEvents["transaction"]) => {
    if (at !== undefined)
      at = mapThrough(at, [transaction, ...appendedTransactions]);
  };
  editor.on("transaction", follow);
  let failed = false;
  try {
    for (const file of files) {
      const content = await upload(file, onBusy);
      if (!content) failed = true;
      if (!content || editor.isDestroyed) continue;
      const chain = editor.chain();
      if (at === undefined) chain.focus().insertContent(content).run();
      else {
        at = blockBoundary(editor.state.doc, at);
        chain.insertContentAt(at, content).run();
      }
    }
  } finally {
    editor.off("transaction", follow);
  }
  if (dropped) playSound(failed ? "error" : "drop");
}

/** The uploaded file as editor content, or null after a toast. */
async function upload(file: File, onBusy: (delta: number) => void) {
  onBusy(1);
  try {
    const uploaded = await uploadFile(file);
    const src = `/api/v1/files/${uploaded.id}`;
    return showable.test(file.type)
      ? { type: "image", attrs: { src, alt: file.name } }
      : {
          type: "paragraph",
          content: [
            {
              type: "text",
              text: file.name,
              marks: [{ type: "link", attrs: { href: src } }],
            },
          ],
        };
  } catch (error) {
    toast.error(errorText(error));
    return null;
  } finally {
    onBusy(-1);
  }
}

/** Opens the file picker and inserts what was chosen at the cursor. */
export function pickFiles(editor: Editor, onBusy: (delta: number) => void) {
  const input = document.createElement("input");
  input.type = "file";
  input.multiple = true;
  input.onchange = () => {
    if (input.files?.length)
      void insertFiles(editor, Array.from(input.files), undefined, onBusy);
  };
  input.click();
}
