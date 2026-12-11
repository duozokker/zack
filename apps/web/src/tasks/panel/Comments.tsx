import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import type { OpOutput } from "@zack/core";
import { useRef, useState } from "react";
import { type PlainKey, useLanguage, useT } from "../../i18n";
import { errorText, op, opKey, opQuery } from "../../lib/api";
import { useActors } from "../../shell/data";
import { ActorName, Avatar } from "../../ui/Avatar";
import { Button, Orb } from "../../ui/Button";
import { cx } from "../../ui/cx";
import { FieldMessage, Textarea } from "../../ui/Input";
import { IconArrowUp } from "../../ui/icons";
import { toast } from "../../ui/Toast";
import { DictateButton } from "../Dictate";
import { type TaskDetail, timeAgo } from "../model";

export const commentsQuery = (num: number) =>
  opQuery("comment.list", { id: num });
type Comment = OpOutput<"comment.list">[number];

const kindKey: Partial<Record<Comment["kind"], PlainKey>> = {
  blocker: "webTasks.commentBlocker",
  answer: "webTasks.commentAnswer",
};

/** Pending agent edits on a task, applied or dismissed by a human. */
export function Suggestions({ task }: { task: TaskDetail }) {
  const t = useT();
  const language = useLanguage();
  const { data } = useQuery(commentsQuery(task.num));
  const actors = useActors();
  const client = useQueryClient();
  const resolve = useMutation({
    mutationFn: ({ id, apply }: { id: string; apply: boolean }) =>
      op(apply ? "suggestion.apply" : "suggestion.dismiss", { id }),
    onSuccess: (_, { apply }) =>
      toast(
        apply
          ? t("webTasks.suggestionApplied")
          : t("webTasks.suggestionDismissed"),
      ),
    onError: (error) => toast.error(errorText(error, language)),
    onSettled: () => {
      void client.invalidateQueries({ queryKey: opKey("comment.list") });
      void client.invalidateQueries({
        queryKey: opKey("task.get", { id: task.num }),
      });
      void client.invalidateQueries({ queryKey: opKey("task.list") });
    },
  });
  const open = (data ?? []).filter(
    (c) => c.kind === "suggestion" && !c.resolvedAt,
  );
  if (!open.length) return null;
  return (
    <section
      aria-label={t("webTasks.suggestionsAria")}
      className="flex flex-col gap-2"
    >
      {open.map((suggestion) => {
        const author = actors.byHandle.get(suggestion.author);
        return (
          <div
            key={suggestion.id}
            className="relative rounded-[16px] bg-[linear-gradient(180deg,rgb(167_139_250/0.12),rgb(111_157_255/0.05))] py-3.5 pr-3.5 pl-[18px] before:absolute before:inset-y-3 before:left-0 before:w-0.5 before:rounded-full before:[background:var(--schimmer-line)]"
          >
            <p className="flex items-center gap-1.5 text-meta text-text-2">
              {author ? (
                <ActorName actor={author} className="text-text" />
              ) : (
                suggestion.author
              )}
              <span>{t("webTasks.suggestsChange")}</span>
            </p>
            {suggestion.patch?.title !== undefined && (
              <div className="mt-2 space-y-0.5">
                {suggestion.patch.base?.title &&
                  suggestion.patch.base.title !== suggestion.patch.title && (
                    <p className="text-meta text-text-3 line-through">
                      {suggestion.patch.base.title}
                    </p>
                  )}
                <p className="text-body font-medium text-text">
                  {suggestion.patch.title}
                </p>
              </div>
            )}
            {suggestion.patch?.body !== undefined && (
              <p className="mt-1.5 text-meta whitespace-pre-wrap text-text-2">
                {suggestion.patch.body || t("webTasks.clearDescription")}
              </p>
            )}
            {suggestion.patch?.side && (
              <p className="mt-1.5 text-meta text-text-2">
                {t(
                  suggestion.patch.side === "sales"
                    ? "projectTaskSide.moveSales"
                    : "projectTaskSide.moveProduct",
                )}
              </p>
            )}
            <div className="mt-3 flex flex-wrap gap-2">
              <Button
                size="sm"
                variant="primary"
                className="max-sm:h-11 max-sm:px-4 pointer-coarse:h-11 pointer-coarse:px-4"
                disabled={resolve.isPending}
                onClick={() =>
                  resolve.mutate({ id: suggestion.id, apply: true })
                }
              >
                {t("webTasks.apply")}
              </Button>
              <Button
                size="sm"
                variant="ghost"
                className="max-sm:h-11 max-sm:px-4 pointer-coarse:h-11 pointer-coarse:px-4"
                disabled={resolve.isPending}
                onClick={() =>
                  resolve.mutate({ id: suggestion.id, apply: false })
                }
              >
                {t("webTasks.discard")}
              </Button>
            </div>
          </div>
        );
      })}
    </section>
  );
}

/** Comments, oldest first, filterable by author (avatar toggles). */
export function Comments({ task }: { task: TaskDetail }) {
  const t = useT();
  const language = useLanguage();
  const { data } = useQuery(commentsQuery(task.num));
  const actors = useActors();
  const [only, setOnly] = useState<string | null>(null);
  const comments = [...(data ?? [])]
    .filter((c) => c.kind !== "suggestion")
    .reverse();
  const authors = [...new Set(comments.map((c) => c.author))];
  const shown = only ? comments.filter((c) => c.author === only) : comments;
  // Empty comments stay quiet: the composer at the bottom is the only affordance.
  if (comments.length === 0) return null;
  return (
    <section aria-labelledby="comments-heading" className="flex flex-col gap-3">
      <div className="flex items-center gap-2">
        <h3
          id="comments-heading"
          className="text-meta font-semibold text-text-2"
        >
          {t("webTasks.commentsHeading")}{" "}
          <span className="tabular font-normal text-text-3">
            {comments.length}
          </span>
        </h3>
        {authors.length > 1 && (
          <fieldset className="ml-auto flex items-center gap-1">
            <legend className="sr-only">{t("webTasks.filterByPerson")}</legend>
            {authors.map((handle) => {
              const actor = actors.byHandle.get(handle);
              const active = only === handle;
              return actor ? (
                <button
                  key={handle}
                  type="button"
                  aria-pressed={active}
                  title={t("webTasks.onlyPerson", {
                    name: actor.kind === "agent" ? actor.handle : actor.name,
                  })}
                  onClick={() => setOnly(active ? null : handle)}
                  className={cx(
                    "press rounded-full p-0.5 outline-none transition-opacity duration-150 focus-visible:outline-solid",
                    only && !active ? "opacity-35" : "opacity-100",
                    active && "shadow-[0_0_0_1.5px_var(--color-strom)]",
                  )}
                >
                  <Avatar actor={actor} size="xs" />
                </button>
              ) : null;
            })}
          </fieldset>
        )}
      </div>
      <ol className="flex flex-col gap-4">
        {shown.map((comment) => {
          const author = actors.byHandle.get(comment.author);
          const agent = comment.actorKind === "agent";
          const kindLabelKey = kindKey[comment.kind];
          return (
            <li key={comment.id} className="flex gap-3">
              {author && <Avatar actor={author} size="md" className="mt-0.5" />}
              <div className="min-w-0 flex-1">
                <p className="flex items-baseline gap-2 text-meta">
                  {author ? (
                    <ActorName
                      actor={author}
                      className="font-semibold text-text"
                    />
                  ) : (
                    <span>{comment.author}</span>
                  )}
                  {kindLabelKey && (
                    <span
                      className={
                        comment.kind === "blocker" ? "text-warn" : "text-text-2"
                      }
                    >
                      {t(kindLabelKey)}
                    </span>
                  )}
                  <time
                    dateTime={comment.createdAt}
                    className="text-[12px] text-text-3"
                  >
                    {timeAgo(comment.createdAt, undefined, language)}
                  </time>
                </p>
                <p
                  className={cx(
                    "mt-0.5 text-body break-words whitespace-pre-wrap text-text",
                    agent &&
                      "relative mt-1.5 rounded-[12px] bg-fill-1 py-2.5 pr-3.5 pl-4 before:absolute before:inset-y-0 before:left-0 before:w-0.5 before:rounded-full before:[background:var(--schimmer-line)]",
                  )}
                >
                  {comment.body}
                </p>
              </div>
            </li>
          );
        })}
      </ol>
    </section>
  );
}

/** The comment field at the bottom of the panel. Ctrl/⌘+Enter sends. */
/** The panel's composer; "Etwas anderes" on a choice focuses it. */
export const composerId = "task-composer";

/**
 * One line at the foot of the panel. Enter sends, Shift+Enter breaks the
 * line, the microphone dictates into it. The text clears on send and comes
 * back if sending fails, so typing on during a slow send loses nothing.
 */
export function CommentComposer({
  num,
  placeholder,
}: {
  num: number;
  placeholder?: string;
}) {
  const t = useT();
  const language = useLanguage();
  const client = useQueryClient();
  const [text, setText] = useState("");
  const field = useRef<HTMLTextAreaElement>(null);
  const [error, setError] = useState<string | null>(null);
  const send = useMutation({
    mutationFn: (body: string) => op("comment.add", { id: num, text: body }),
    onError: (failure, body) => {
      setText((current) => (current.trim() ? `${body}\n${current}` : body));
      setError(errorText(failure, language));
    },
    onSettled: () =>
      client.invalidateQueries({ queryKey: opKey("comment.list") }),
  });
  const submit = () => {
    const body = text.trim();
    if (!body) return;
    setText("");
    setError(null);
    send.mutate(body);
  };
  return (
    <form
      className="relative shrink-0 px-6 pt-2 pb-[max(14px,var(--safe-bottom))] max-sm:px-5"
      onSubmit={(event) => {
        event.preventDefault();
        submit();
      }}
    >
      <div className="well flex items-end gap-1.5 rounded-[24px] py-[5px] pr-[5px] pl-[18px] transition-shadow duration-150 focus-within:shadow-[inset_0_0_0_1.5px_var(--color-strom),0_0_0_4px_rgb(111_157_255/0.22)]">
        <Textarea
          bare
          ref={field}
          id={composerId}
          aria-label={t("webTasks.commentLabel")}
          aria-invalid={!!error}
          placeholder={placeholder ?? t("webTasks.writeComment")}
          value={text}
          onChange={(event) => {
            setText(event.target.value);
            setError(null);
          }}
          onKeyDown={(event) => {
            if (
              event.key === "Enter" &&
              !event.shiftKey &&
              !event.nativeEvent.isComposing
            ) {
              event.preventDefault();
              submit();
            }
          }}
          className="max-h-40 min-h-6 self-center overflow-y-auto py-[7px] text-body"
        />
        <DictateButton field={field} onText={setText} />
        {text.trim().length > 0 && (
          <Orb
            type="submit"
            size="sm"
            data-sound="press"
            aria-label={t("webTasks.send")}
            title={t("webTasks.sendHint")}
            className="max-sm:size-11 pointer-coarse:size-11"
          >
            <IconArrowUp size={16} />
          </Orb>
        )}
      </div>
      <FieldMessage>{error}</FieldMessage>
    </form>
  );
}
