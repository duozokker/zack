import { createFileRoute } from "@tanstack/react-router";
import { type Translate, t as translate } from "@zack/i18n";
import { type ReactNode, useState } from "react";
import { useT } from "../../i18n";
import { PageColumn, PageHeader } from "../../shell/PageHeader";
import type { Actor, Project, TaskCard } from "../../tasks/model";
import { TaskCheck, TaskRow } from "../../tasks/TaskRow";
import { Avatar } from "../../ui/Avatar";
import { Button } from "../../ui/Button";
import { Chip, FieldChip } from "../../ui/Chip";
import { Dialog, Sheet } from "../../ui/Dialog";
import { EmptyState } from "../../ui/EmptyState";
import { FieldMessage, Input, Textarea } from "../../ui/Input";
import {
  IconCalendar,
  IconCheck,
  IconFolder,
  IconPlay,
  IconPlus,
  IconTrash,
  IconUser,
  WeightGlyph,
} from "../../ui/icons";
import { Kbd } from "../../ui/Kbd";
import { Menu, Popover } from "../../ui/Menu";
import { MetalFill, useMetalRing } from "../../ui/Metal";
import { toast, undoToast } from "../../ui/Toast";
import { Tooltip } from "../../ui/Tooltip";

/** Hidden page: every primitive and state, including worst-case data. */
export const Route = createFileRoute("/_app/styleguide")({
  head: ({ match }) => ({
    meta: [
      { title: translate(match.context.language, "styleguide.pageTitle") },
    ],
  }),
  component: Styleguide,
});

function Section({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="flex flex-col gap-4 border-t border-line py-8">
      <h2 className="text-eyebrow font-medium text-text-3">{title}</h2>
      {children}
    </section>
  );
}

const Row = ({ children }: { children: ReactNode }) => (
  <div className="flex flex-wrap items-center gap-3">{children}</div>
);

const human = (handle: string, name: string): Actor => ({
  id: handle,
  handle,
  name,
  kind: "human",
  role: "member",
  color: null,
  ownerId: null,
  workFrom: null,
  disabledAt: null,
  capabilityProfile: null,
  actionPolicy: null,
  autonomyPreset: null,
  slackUserId: null,
  signedIn: true,
  language: null,
  recipientLanguage: "de",
  dailyCapacityMinutes: null,
  createdAt: "2026-01-01T00:00:00.000Z",
});
// i18n-ignore: fictional actor name
const toni = human("toni", "Toni Hartwig");
const guest = human("guest", "R.");
const agent: Actor = { ...human("toni-agent", "Toni"), kind: "agent" };
const project = (name: string, tier: Project["tier"]): Project => ({
  id: name,
  slug: name.toLowerCase(),
  name,
  tier,
  parentId: null,
  focus: null,
  color: null,
  sort: 0,
  statusText: null,
  statusAt: null,
  statusBy: null,
  archivedAt: null,
  dormantAt: null,
  lastActivityAt: null,
  clientId: null,
  client: null,
  billable: false,
  note: null,
  externalRef: null,
  budgetMinutes: null,
  budgetMonthly: false,
  open: { total: 0, sales: 0, produkt: 0 },
  createdAt: "2026-01-01T00:00:00.000Z",
});
const demoProject = project("Demo", "produkt");
function exampleRows(t: Translate) {
  const longProject = project(
    t("styleguide.sampleProjectKilnScheduleAndMigration"),
    "beratung",
  );

  let next = 900;
  const card = (fields: Partial<TaskCard>): TaskCard => ({
    id: String(next),
    num: next++,
    title: t("styleguide.prepareForTheDemo"),
    previousRun: null,
    stand: null,
    clarifications: null,
    preview: null,
    status: "todo",
    weight: "easy",
    priority: "mid",
    assignee: "toni",
    assigneeKind: "human",
    creator: "toni",
    creatorKind: "human",
    project: "demo",
    side: null,
    tags: [],
    plannedOn: null,
    dueOn: null,
    expiresAt: null,
    trashedAt: null,
    blocker: null,
    updatedAt: new Date().toISOString(),
    voiceFileId: null,
    trackedSeconds: 0,
    timing: [],
    idea: null,
    experimentId: null,
    record: false,
    unconfirmed: false,
    ...fields,
  });
  const inDays = (days: number) =>
    new Date(Date.now() + days * 86_400_000).toISOString();

  const rows: {
    label: string;
    task: TaskCard;
    props?: Partial<Parameters<typeof TaskRow>[0]>;
  }[] = [
    {
      label: t("desktopTime.invoiceOpen"),
      task: card({ side: "sales", dueOn: inDays(2).slice(0, 10) }),
    },
    {
      label: t("styleguide.inProgressHighPriority"),
      task: card({ status: "doing", priority: "high", weight: "hard" }),
    },
    {
      label: t("styleguide.selected"),
      task: card({ weight: "big", side: "produkt" }),
      props: { selected: true },
    },
    {
      label: t("desktopGraph.blocked"),
      task: card({
        blocker: t("styleguide.waitingForTheProviderToSend"),
      }),
    },
    {
      label: t("styleguide.agentDraft"),
      task: card({ status: "draft", creator: "toni-agent" }),
      props: { creator: agent },
    },
    {
      label: t("labels.statusReview"),
      task: card({ status: "review", weight: "big", assignee: "guest" }),
      props: { assignee: guest },
    },
    {
      label: t("styleguide.backlogExpiresTomorrow"),
      task: card({ status: "backlog", expiresAt: inDays(1) }),
    },
    {
      label: t("webViews.unassigned"),
      task: card({ assignee: null }),
      props: { assignee: undefined },
    },
    {
      label: t("styleguide.worstCaseLongWordsLongProject"),
      task: card({
        title: t("styleguide.reviewTheDataProtectionImpactAssessment"),
        status: "doing",
        priority: "high",
        weight: "big",
        side: "sales",
        dueOn: inDays(30).slice(0, 10),
        creator: "toni-agent",
      }),
      props: { project: longProject, creator: agent },
    },
    {
      label: t("styleguide.worstCaseOneCharacterNoProject"),
      task: card({ title: "x", project: null }),
      props: { project: undefined },
    },
  ];

  return rows;
}

function Styleguide() {
  const t = useT();
  const rows = exampleRows(t);
  const [dialog, setDialog] = useState(false);
  const [sheet, setSheet] = useState(false);
  const ring = useMetalRing({ kind: "gold", width: 1.5 });
  return (
    <PageColumn>
      <PageHeader
        title={t("styleguide.styleGuide")}
        meta={t("styleguide.allComponentsAndStates")}
      />

      <Section title={t("styleguide.buttons")}>
        <Row>
          <Button
            variant="primary"
            icon={<IconPlus size={14} />}
            shortcut="newTask"
          >
            {t("desktopApp.newTask")}
          </Button>
          <Button variant="secondary">{t("styleguide.secondary")}</Button>
          <Button variant="ghost">{t("styleguide.ghost")}</Button>
          <Button variant="danger" icon={<IconTrash size={14} />}>
            {t("desktopTime.delete")}
          </Button>
          <Button
            variant="secondary"
            square
            aria-label={t("serverSlack.start")}
            icon={<IconPlay size={14} />}
          />
        </Row>
        <Row>
          <Button variant="primary" size="sm">
            {t("styleguide.small")}
          </Button>
          <Button variant="primary" size="lg">
            {t("labels.weightBig")}
          </Button>
          <Button variant="primary" disabled>
            {t("styleguide.disabled")}
          </Button>
          <Button variant="secondary" disabled>
            {t("styleguide.disabled")}
          </Button>
        </Row>
      </Section>

      <Section title={t("styleguide.metal")}>
        <Row>
          {(["chrome", "gold", "rose", "gunmetal"] as const).map((kind) => (
            <MetalFill
              key={kind}
              kind={kind}
              label={kind}
              className="h-10 w-24 rounded-control"
            />
          ))}
        </Row>
        <Row>
          <span
            {...ring.props}
            className={`${ring.className} rounded-card px-4 py-3 text-meta`}
          >
            {t("styleguide.staticGoldRing")}
          </span>
          <MetalFill kind="gold" className="h-4 w-[3px] rounded-full" />
          <span className="text-meta text-text-2">
            {t("styleguide.priorityBar")}
          </span>
          <MetalFill kind="rose" className="size-1.5 rounded-full" />
          <span className="text-meta text-text-2">{t("labels.sideSales")}</span>
          <MetalFill kind="gunmetal" className="size-1.5 rounded-full" />
          <span className="text-meta text-text-2">
            {t("labels.sideProduct")}
          </span>
        </Row>
      </Section>

      <Section title={t("styleguide.chips")}>
        <Row>
          <Chip>{t("styleguide.default")}</Chip>
          <Chip tone="draft">{t("serverSlack.draft")}</Chip>
          <Chip tone="gold">{t("serverSlack.kindApproval")}</Chip>
          <Chip tone="warn">{t("desktopGraph.blocked")}</Chip>
          <Chip tone="danger">1d</Chip>
          <Chip tone="ok" icon={<IconCheck size={12} />}>
            {t("serverSlack.actionDone")}
          </Chip>
        </Row>
        <Row>
          <FieldChip
            label={t("labels.fieldAssignee")}
            value={toni.name ?? toni.handle}
            icon={<Avatar actor={toni} size="xs" />}
          />
          <FieldChip
            label={t("serverSlack.fieldProject")}
            icon={<IconFolder size={14} />}
          />
          <FieldChip
            label={t("labels.fieldWeight")}
            value={t("labels.weightBig")}
            icon={<WeightGlyph weight="big" />}
          />
          <FieldChip
            label={t("labels.fieldDue")}
            icon={<IconCalendar size={14} />}
          />
        </Row>
      </Section>

      <Section title={t("styleguide.avatars")}>
        <Row>
          <Avatar actor={toni} size="lg" me />
          <Avatar actor={guest} size="lg" />
          <Avatar actor={agent} size="lg" />
          <Avatar actor={toni} size="md" me />
          <Avatar actor={guest} size="sm" />
          <Avatar actor={agent} size="xs" />
        </Row>
      </Section>

      <Section title={t("styleguide.keys")}>
        <Row>
          <Kbd shortcut="palette" />
          <Kbd shortcut="nav.heute" />
          <Kbd shortcut="list.down" all />
          <Kbd keys={["Esc"]} />
        </Row>
      </Section>

      <Section title={t("styleguide.inputs")}>
        <div className="grid max-w-md gap-3">
          <Input
            placeholder={t("styleguide.nameExampleCom")}
            aria-label={t("styleguide.example")}
          />
          <Input
            defaultValue={t("errors.tooLongSubject")}
            aria-label={t("styleguide.error")}
            aria-invalid
          />
          <FieldMessage>
            {t("styleguide.tooLong168120CharactersPlease")}
          </FieldMessage>
          <Input
            placeholder={t("styleguide.disabled")}
            aria-label={t("styleguide.disabled")}
            disabled
          />
          <Textarea
            placeholder={t("styleguide.growsWithTheText")}
            aria-label={t("styleguide.multiline")}
          />
        </div>
      </Section>

      <Section title={t("styleguide.menusPopoverTooltip")}>
        <Row>
          <Menu
            label={t("desktopTime.actions")}
            trigger={<Button>{t("styleguide.menu")}</Button>}
            items={[
              {
                label: t("serverSlack.start"),
                icon: <IconPlay />,
                shortcut: "task.start",
                onSelect: () => {},
              },
              {
                label: t("desktopShortcuts.assign"),
                icon: <IconUser />,
                shortcut: "task.assign",
                onSelect: () => {},
              },
              {
                label: t("styleguide.unavailable"),
                onSelect: () => {},
                disabled: true,
              },
              "separator",
              {
                label: t("desktopShell.trash"),
                icon: <IconTrash />,
                tone: "danger",
                onSelect: () => {},
              },
            ]}
          />
          <Popover
            trigger={<Button>{t("styleguide.popover")}</Button>}
            className="w-64 p-4 text-meta text-text-2"
          >
            {t("styleguide.popoversFloatOnGlassAndFollow")}
          </Popover>
          <Tooltip content={t("desktopApp.newTask")} shortcut="newTask">
            <Button variant="ghost">{t("styleguide.tooltip")}</Button>
          </Tooltip>
        </Row>
      </Section>

      <Section title={t("styleguide.dialogSheetToast")}>
        <Row>
          <Button onClick={() => setDialog(true)}>
            {t("styleguide.dialog")}
          </Button>
          <Button onClick={() => setSheet(true)}>
            {t("styleguide.sheet")}
          </Button>
          <Button
            onClick={() =>
              toast(t("styleguide.createdZ48"), {
                description: t("styleguide.scheduleACallback"),
              })
            }
          >
            {t("styleguide.toast")}
          </Button>
          <Button
            onClick={() =>
              undoToast(t("styleguide.doneZ12"), () =>
                toast(t("webWiki.rueckgaengigGemacht")),
              )
            }
          >
            {t("styleguide.toastWithUndo")}
          </Button>
          <Button onClick={() => toast.error(t("errors.offline"))}>
            {t("styleguide.error")}
          </Button>
        </Row>
        <Dialog
          open={dialog}
          onOpenChange={setDialog}
          title={t("styleguide.dialog")}
          description={t("styleguide.forOccasionalDecisions")}
        >
          <div className="flex justify-end gap-2 p-5">
            <Button variant="ghost" onClick={() => setDialog(false)}>
              {t("webAsse.abbrechen")}
            </Button>
            <Button variant="primary" onClick={() => setDialog(false)}>
              {t("serverSlack.confirm")}
            </Button>
          </div>
        </Dialog>
        <Sheet
          open={sheet}
          onOpenChange={setSheet}
          title={t("styleguide.sheet")}
          scope="modal"
        >
          <div className="p-6 text-body text-text-2">
            {t("styleguide.theDetailPanelIs480Px")}
          </div>
        </Sheet>
      </Section>

      <Section title={t("styleguide.emptyState")}>
        <div className="rounded-card border border-line">
          <EmptyState
            action={
              <Button variant="secondary">{t("styleguide.addTask")}</Button>
            }
          >
            {t("webInbox.allDone")}
          </EmptyState>
        </div>
      </Section>

      <Section title={t("desktopProjects.tasks")}>
        <Row>
          {(["draft", "todo", "doing", "review", "done"] as const).map(
            (status) => (
              <span
                key={status}
                className="flex items-center gap-2 text-meta text-text-2"
              >
                <TaskCheck
                  status={status}
                  done={status === "done"}
                  label={status}
                />
                {status}
              </span>
            ),
          )}
        </Row>
        <div className="flex flex-col gap-1">
          {rows.map(({ label, task, props }) => (
            <div key={task.num}>
              <p className="px-3.5 pt-3 pb-1 text-[12px] text-text-3">
                {label}
              </p>
              <TaskRow
                task={task}
                assignee={toni}
                project={demoProject}
                creator={toni}
                meHandle="toni"
                onOpen={() => {}}
                onCheck={() => {}}
                {...props}
              />
            </div>
          ))}
        </div>
      </Section>
    </PageColumn>
  );
}
