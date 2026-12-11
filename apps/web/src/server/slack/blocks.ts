import type { Language } from "@zack/core";
import type { AgentCard } from "@zack/core/agent";
import { isLanguage, t } from "@zack/i18n";
import type { Block } from "./client";
import { escapeSlack } from "./client";
import type { SlackConfig } from "./config";

export function taskUrl(config: SlackConfig, num: number) {
  const url = new URL(config.appUrl);
  url.pathname = "/";
  url.search = new URLSearchParams({ t: String(num) }).toString();
  return url.toString();
}
export function docUrl(config: SlackConfig, slug: string) {
  const url = new URL(config.appUrl);
  url.pathname = `/wiki/${encodeURIComponent(slug)}`;
  url.search = "";
  return url.toString();
}

/** Turns bare task references into Markdown links, leaving existing links alone. */
export function linkTasks(text: string, config: SlackConfig) {
  return text.replace(
    /(\[[^\]]*\]\([^)]*\))|(?<![\w/[-])Z-(\d{1,9})\b(?!\]|\()/g,
    (_match, link: string | undefined, num: string | undefined) =>
      link ? link : `[Z-${num}](${taskUrl(config, Number(num))})`,
  );
}

/** Markdown answer as plain notification text: links keep their label. */
export function plainText(markdown: string) {
  return escapeSlack(
    markdown
      .replace(/\[([^\]]*)\]\([^)]*\)/g, "$1")
      .replace(/\*\*([^*]+)\*\*/g, "$1")
      .slice(0, 3_000),
  );
}

export function mrkdwnTask(
  config: SlackConfig,
  task: { num: number; title: string },
) {
  return `<${taskUrl(config, task.num)}|Z-${task.num}> ${escapeSlack(task.title.replace(/\s+/g, " "))}`;
}

const button = (
  text: string,
  actionId: string,
  value: string,
  style?: "primary" | "danger",
) => ({
  type: "button",
  text: { type: "plain_text", text, emoji: false },
  action_id: actionId,
  value,
  ...(style ? { style } : {}),
});

/** One section plus yes/no buttons. The block id lets a click replace exactly this row. */
export function actionRow(
  id: string,
  text: string,
  language: Language,
  yes: string,
  no?: string,
  style?: "primary" | "danger",
): Block[] {
  return [
    {
      type: "section",
      block_id: `txt:${id}`,
      text: { type: "mrkdwn", text },
    },
    buttonsRow(id, language, yes, no, style),
  ];
}

/**
 * A card's language rides on its block ids for its whole life (docs/i18n.md),
 * so everything written onto it later uses it. Cards from before are German.
 */
export const actBlock = (id: string, language: Language) =>
  `act:${id}:${language}`;
export const threadHelpBlock = (language: Language) =>
  `zack:thread-help:${language}`;
export const threadOutcomeBlock = (language: Language) =>
  `zack:thread-outcome:${language}`;
export const isThreadHelp = (block: Block) =>
  String(block.block_id ?? "").startsWith("zack:thread-help");
export const isThreadOutcome = (block: Block) =>
  String(block.block_id ?? "").startsWith("zack:thread-outcome");
export function cardLanguage(blocks: Block[] | undefined): Language {
  for (const block of blocks ?? []) {
    const id = String(block.block_id ?? "");
    const language = id.slice(id.lastIndexOf(":") + 1);
    if (/^(act|zack:thread-(help|outcome)):/.test(id) && isLanguage(language))
      return language;
  }
  return "de";
}

type Inline =
  | { type: "text"; text: string; style?: { bold?: boolean } }
  | { type: "link"; url: string; text: string };
/**
 * Stored values are shown literally: rich text elements are never read as
 * mrkdwn, so "*Pflicht*" shows its asterisks, and a preformatted block keeps
 * line breaks and spacing.
 */
function literal(id: string, line: Inline[], detail?: string): Block {
  return {
    type: "rich_text",
    block_id: `txt:${id}`,
    elements: [
      { type: "rich_text_section", elements: line },
      ...(detail
        ? [
            {
              type: "rich_text_preformatted",
              elements: [{ type: "text", text: detail }],
            },
          ]
        : []),
    ],
  };
}
function buttonsRow(
  id: string,
  language: Language,
  yes: string,
  no?: string,
  style?: "primary" | "danger",
): Block {
  return {
    type: "actions",
    block_id: actBlock(id, language),
    elements: [
      button(yes, "zack:yes", id, style),
      ...(no ? [button(no, "zack:no", id)] : []),
    ],
  };
}

/** What the click will write, from the stored action, under the card's label. */
function detailed(
  prefix: string,
  card: Extract<AgentCard, { kind: "action" }>,
) {
  const room = 2_900 - prefix.length - card.label.length;
  const detail = card.detail ?? "";
  const shown = Array.from(detail).slice(0, Math.max(0, room)).join("");
  return {
    block: literal(
      card.action,
      [
        { type: "text", text: prefix, style: { bold: true } },
        { type: "text", text: card.label },
      ],
      shown || undefined,
    ),
    cut: shown !== detail,
  };
}

function itemUrl(config: SlackConfig, target?: string) {
  if (target?.startsWith("task:"))
    return taskUrl(config, Number(target.slice(5)));
  if (target?.startsWith("doc:")) return docUrl(config, target.slice(4));
  return new URL("/", config.appUrl).toString();
}

/**
 * A row that approves a stored action. Approval is offered only where the
 * person can see everything it writes: on the card when nothing is clipped,
 * else in the complete view ("Ganz ansehen"), and when even that cannot hold
 * it, only in Zack itself.
 */
function reviewRow(
  card: Extract<AgentCard, { kind: "action" }>,
  label: string,
  yes: string,
  no: string,
  style: "primary" | "danger",
  config: SlackConfig,
  language: Language,
): Block[] {
  const shown = detailed(label, card);
  if (!card.large && !card.full && !shown.cut)
    return [shown.block, buttonsRow(card.action, language, yes, no, style)];
  return [
    shown.block,
    {
      type: "actions",
      block_id: actBlock(card.action, language),
      elements: [
        card.large
          ? {
              type: "button",
              text: {
                type: "plain_text",
                text: t(language, "serverSlack.openInZack"),
                emoji: false,
              },
              action_id: "zack:link",
              url: itemUrl(config, card.target),
            }
          : button(
              t(language, "serverSlack.viewFull"),
              "zack:view",
              card.action,
              style,
            ),
        button(no, "zack:no", card.action),
      ],
    },
    context(
      t(language, card.large ? "serverSlack.tooLarge" : "serverSlack.clipped"),
    ),
  ];
}

export function cardBlocks(
  cards: AgentCard[],
  config: SlackConfig,
  language: Language,
) {
  const blocks: Block[] = [];
  for (const card of cards.slice(0, 12)) {
    if (card.kind === "draft")
      blocks.push(
        literal(card.action, [
          {
            type: "text",
            text: `${t(language, "serverSlack.draft")} `,
            style: { bold: true },
          },
          {
            type: "link",
            url: taskUrl(config, card.num),
            text: `Z-${card.num}`,
          },
          { type: "text", text: ` ${card.title.replace(/\s+/g, " ")}` },
        ]),
        buttonsRow(
          card.action,
          language,
          t(language, "serverSlack.accept"),
          t(language, "serverSlack.discard"),
          "primary",
        ),
      );
    else if (card.mode === "undo")
      blocks.push(
        literal(card.action, [{ type: "text", text: `✓ ${card.label}` }]),
        buttonsRow(card.action, language, t(language, "serverSlack.undo")),
      );
    else if (card.mode === "confirm")
      blocks.push(
        ...reviewRow(
          card,
          `${t(language, "serverSlack.confirmPrefix")} `,
          t(language, "serverSlack.confirm"),
          t(language, "serverSlack.cancel"),
          "danger",
          config,
          language,
        ),
      );
    else
      blocks.push(
        ...reviewRow(
          card,
          `${t(language, "serverSlack.suggestionPrefix")} `,
          t(
            language,
            card.mode === "suggestion"
              ? "serverSlack.apply"
              : "serverSlack.run",
          ),
          t(language, "serverSlack.decline"),
          "primary",
          config,
          language,
        ),
      );
  }
  if (cards.length > 12)
    blocks.push({
      type: "context",
      elements: [
        {
          type: "mrkdwn",
          text: t(language, "serverSlack.more", { count: cards.length - 12 }),
        },
      ],
    });
  return blocks;
}

export function answerBlocks(
  answer: string,
  cards: AgentCard[],
  config: SlackConfig,
  language: Language,
): Block[] {
  return [
    { type: "markdown", text: linkTasks(answer, config).slice(0, 11_000) },
    ...cardBlocks(cards, config, language),
  ];
}

/** The retry button is bound to the failed attempt it belongs to. */
export function retryBlocks(
  jobId: string,
  attempt: number,
  language: Language,
): Block[] {
  return [
    {
      type: "section",
      text: {
        type: "mrkdwn",
        text: t(language, "serverSlack.failedNothingTwice"),
      },
    },
    {
      type: "actions",
      block_id: `retry:${jobId}:${attempt}`,
      elements: [
        button(
          t(language, "serverSlack.tryAgain"),
          "zack:retry",
          `${jobId}#${attempt}`,
          "primary",
        ),
      ],
    },
  ];
}

/** A failed or undelivered extraction: retry, keyed to the source and round. */
export function sourceRetryBlocks(
  text: string,
  sourceId: string,
  round: number,
  language: Language,
): Block[] {
  return [
    { type: "section", text: { type: "mrkdwn", text: escapeSlack(text) } },
    {
      type: "actions",
      block_id: `source:${sourceId}:${round}`,
      elements: [
        button(
          t(language, "serverSlack.tryAgain"),
          "zack:source",
          `${sourceId}#${round}`,
          "primary",
        ),
      ],
    },
  ];
}

export const context = (text: string): Block => ({
  type: "context",
  elements: [{ type: "mrkdwn", text }],
});
