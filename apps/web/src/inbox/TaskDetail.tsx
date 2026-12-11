import { useLanguage, useT } from "../i18n";
import { statusKey } from "../tasks/labels";
import { timeAgo } from "../tasks/model";
import { History } from "../tasks/panel/History";
import { useTask } from "../tasks/queries";

/**
 * What a card opens to, in place: the whole text, why it is here, the task's
 * state and what happened so far. Read only; it fetches when it opens.
 */
export function TaskDetail({
  num,
  readOnly = false,
  why,
  body,
}: {
  num: number;
  readOnly?: boolean;
  why?: string;
  body?: string;
}) {
  const t = useT();
  const language = useLanguage();
  const { data, isPending } = useTask(num);
  const full = data?.body?.trim() || body?.trim();
  const comments = (data?.comments ?? []).slice(-3);
  return (
    <div className="grid gap-4 text-[15px] leading-[22px]">
      {why && <Section name={t("webInbox.whyYouSee")}>{why}</Section>}
      <Section name={t("webInbox.fullText")}>
        <span className="whitespace-pre-line break-words">
          {full ||
            (isPending ? t("webInbox.loading") : t("webInbox.noMoreText"))}
        </span>
      </Section>
      {data && (
        <Section name={t("webInbox.taskState")}>
          <span className="font-semibold">{t(statusKey[data.status])}</span>
          <span className="block text-meta text-text-2">
            {t("webInbox.createdBy", { name: data.creatorName })} ·{" "}
            {timeAgo(data.createdAt, undefined, language)}
            <br />
            {t("webInbox.assignedTo", {
              name: data.assigneeName ?? t("webInbox.nobody"),
            })}
          </span>
        </Section>
      )}
      {comments.length > 0 && (
        <Section name={t("webInbox.latestComments")}>
          <ul className="grid gap-1.5">
            {comments.map((comment) => (
              <li key={comment.id} className="text-text-2">
                <span className="text-text">{comment.author}</span>{" "}
                {comment.body}
              </li>
            ))}
          </ul>
        </Section>
      )}
      <History num={num} readOnly={readOnly} />
    </div>
  );
}

function Section({
  name,
  children,
}: {
  name: string;
  children: React.ReactNode;
}) {
  return (
    <section className="grid gap-0.5">
      <h3 className="text-meta font-semibold text-text-2">{name}</h3>
      <div className="text-text">{children}</div>
    </section>
  );
}
