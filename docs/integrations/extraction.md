# AI extraction

<!-- operations: source -->

Set `ANTHROPIC_API_KEY` on the Zack server. The AI guide (`zack docs get ai`) explains which model runs, what it costs and what happens without a model.

`source.ingest` stores the text and starts extraction in the background. `source.list` and `source.get` return the number of linked tasks in `drafts.total` and the number of remaining drafts in `drafts.pending`. Pass `text: true` to include the source text in `source.get`. The `meta` field contains more extraction details.

- `duplicates` maps draft numbers to open task numbers that might overlap.
- `furtherMentions` summarizes additional task suggestions.
- `projectStatusSuggestions` lists proposed project status changes for review.

For a failed voice memo, `source.get` and `source.list` return an English `error` and
the `voiceFailure` code: `transcription_failed`, `summary_failed` or an AI problem code.
`voiceFailure` is null when there is no voice failure diagnosis.

Extraction can suggest accomplishments with evidence from a transcript. In the Inbox, you can review each suggestion and its quote, accept it or dismiss it. Accepted accomplishments appear under **Asse** (Aces).

Retry failed extraction with `source.retry`. If the model cannot run because the key is missing or invalid, or because credit or budget has run out, the source explains why in one sentence. A connected agent gets a task to review the source itself.

Measure extraction with real models by running `bun packages/core/eval/ai-eval.ts --jobs source.extract`. See the AI guide for results.
