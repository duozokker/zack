import {
  draggable,
  dropTargetForElements,
  monitorForElements,
} from "@atlaskit/pragmatic-drag-and-drop/element/adapter";
import { useNavigate } from "@tanstack/react-router";
import { memo, useEffect, useMemo, useRef, useState } from "react";
import { type PlainKey, useT } from "../i18n";
import { useShortcut } from "../keyboard/registry";
import { playSound } from "../settings/sound";
import { useActors, useMe } from "../shell/data";
import { Avatar } from "../ui/Avatar";
import { Button } from "../ui/Button";
import { Chip } from "../ui/Chip";
import { cx } from "../ui/cx";
import { EmptyState } from "../ui/EmptyState";
import { DecisionDialog } from "./DecisionDialog";
import { type IdeaListItem, type IdeaStage, ideaId, stageLabel } from "./model";
import { useIdeaMutations } from "./queries";

const columns = ["funke", "auswahl", "validierung", "entschieden"] as const;
type PipelineColumn = (typeof columns)[number];

const columnLabel: Record<PipelineColumn, PlainKey> = {
  funke: "webIdeas.spark",
  auswahl: "webIdeas.shortlist",
  validierung: "webIdeas.validation",
  entschieden: "webIdeas.decided",
};

const isColumn = (value: unknown): value is PipelineColumn =>
  columns.includes(value as PipelineColumn);

function columnFor(stage: IdeaStage): PipelineColumn {
  if (stage === "funke" || stage === "auswahl" || stage === "validierung")
    return stage;
  return "entschieden";
}

export function PipelineView({
  ideas,
  onNewIdea,
}: {
  ideas: IdeaListItem[];
  onNewIdea: () => void;
}) {
  const t = useT();
  const { run } = useIdeaMutations();
  const navigate = useNavigate();
  const [selectedNum, setSelectedNum] = useState<number | null>(null);
  const [deciding, setDeciding] = useState<IdeaListItem | null>(null);

  const byColumn = useMemo(
    () =>
      Object.fromEntries(
        columns.map((col) => [
          col,
          ideas.filter((item) => columnFor(item.stage) === col),
        ]),
      ) as Record<PipelineColumn, IdeaListItem[]>,
    [ideas],
  );

  const selected = ideas.find((i) => i.num === selectedNum) ?? null;

  /** A drag drop sounds once its write is confirmed, and errors if it fails. */
  const settled = (saving: Promise<unknown>, dropped: boolean) => {
    if (!dropped) return void saving;
    void saving.then(
      () => playSound("drop"),
      () => playSound("error"),
    );
  };
  const move = (
    item: IdeaListItem,
    target: PipelineColumn,
    dropped = false,
  ) => {
    const current = columnFor(item.stage);
    if (current === target) return;
    if (target === "entschieden") {
      setDeciding(item);
      return;
    }
    if (current === "entschieden") {
      settled(
        run(
          "idea.reopen",
          { id: item.num, stage: target },
          t("webIdeas.reopenedAtStage", {
            idea: ideaId(item.num),
            stage: t(columnLabel[target]),
          }),
          true,
        ),
        dropped,
      );
      return;
    }
    settled(
      run(
        "idea.stage",
        { id: item.num, stage: target },
        t("webIdeas.stageMoved", {
          idea: ideaId(item.num),
          stage: t(columnLabel[target]),
        }),
        true,
      ),
      dropped,
    );
  };

  const moveRef = useRef(move);
  moveRef.current = move;
  const ideasRef = useRef(ideas);
  ideasRef.current = ideas;

  useEffect(
    () =>
      monitorForElements({
        canMonitor: ({ source }) => source.data.kind === "idea",
        onDrop: ({ source, location }) => {
          const target = location.current.dropTargets[0]?.data;
          const col = target?.column;
          const item = ideasRef.current.find((i) => i.num === source.data.num);
          if (item && isColumn(col)) {
            setSelectedNum(item.num);
            moveRef.current(item, col, true);
          }
        },
      }),
    [],
  );

  const position = () => {
    if (!selected) return null;
    const col = columnFor(selected.stage);
    const column = columns.indexOf(col);
    const index = byColumn[col].findIndex((i) => i.num === selected.num);
    return { column, index };
  };

  const select = (column: number, index: number) => {
    const list = byColumn[columns[column]];
    const item = list[Math.max(0, Math.min(list.length - 1, index))];
    if (!item) return;
    setSelectedNum(item.num);
    document
      .querySelector(`[data-idea-card="${item.num}"]`)
      ?.scrollIntoView({ block: "nearest", inline: "nearest" });
  };

  const first = () => {
    const column = columns.findIndex((c) => byColumn[c].length);
    if (column >= 0) select(column, 0);
  };

  const vertical = (delta: number) => {
    const at = position();
    if (!at) return first();
    select(at.column, at.index + delta);
  };

  const horizontal = (delta: number) => {
    const at = position();
    if (!at) return first();
    for (
      let col = at.column + delta;
      col >= 0 && col < columns.length;
      col += delta
    ) {
      if (byColumn[columns[col]].length) return select(col, at.index);
    }
  };

  const shift = (delta: number) => {
    const at = position();
    if (!selected || !at) return;
    const target = columns[at.column + delta];
    if (target) move(selected, target);
  };

  useShortcut("list.down", () => vertical(1));
  useShortcut("list.up", () => vertical(-1));
  useShortcut("list.right", () => horizontal(1));
  useShortcut("list.left", () => horizontal(-1));
  useShortcut("task.moveRight", () => shift(1));
  useShortcut("task.moveLeft", () => shift(-1));
  useShortcut("list.open", () => {
    if (selected)
      void navigate({
        to: "/ideen/$ref",
        params: { ref: ideaId(selected.num) },
      });
  });

  if (ideas.length === 0) {
    return (
      <EmptyState
        action={
          <Button variant="primary" onClick={onNewIdea}>
            {t("webIdeas.ersteIdeeFesthalten")}
          </Button>
        }
      >
        {t("webIdeas.hierWandernIdeenVon")}
      </EmptyState>
    );
  }

  const validatingCount = byColumn.validierung.length;

  return (
    <div className="flex flex-col gap-4">
      {validatingCount > 3 && (
        <div className="relative rounded-card bg-bernstein/10 px-4 py-2.5 text-meta text-text shadow-[inset_0_0_0_1px_rgb(255_196_90/0.32)]">
          <span
            aria-hidden="true"
            className="edge-bernstein absolute top-2.5 bottom-2.5 left-0 w-[3px] rounded-full"
          />
          <span className="pl-1.5">
            {t("webIdeas.gerade")}{" "}
            <strong className="font-semibold">
              {t("webIdeas.ideen2", { validatingCount })}
            </strong>{" "}
            {t("webIdeas.gleichzeitigInValidierungDrei")}
          </span>
        </div>
      )}

      <div className="-mx-4 overflow-x-auto px-4 pb-4 sm:-mx-8 sm:px-8">
        <div className="grid min-w-[980px] grid-cols-4 gap-3">
          {columns.map((column) => (
            <PipelineColumnBox
              key={column}
              column={column}
              ideas={byColumn[column]}
              selectedNum={selected?.num ?? null}
              onSelect={setSelectedNum}
              onMove={move}
            />
          ))}
        </div>
      </div>

      {deciding && (
        <DecisionDialog
          open={Boolean(deciding)}
          onOpenChange={(open) => {
            if (!open) setDeciding(null);
          }}
          idea={deciding}
          initialDecision="geparkt"
        />
      )}
    </div>
  );
}

function PipelineColumnBox({
  column,
  ideas,
  selectedNum,
  onSelect,
  onMove,
}: {
  column: PipelineColumn;
  ideas: IdeaListItem[];
  selectedNum: number | null;
  onSelect: (num: number) => void;
  onMove: (item: IdeaListItem, target: PipelineColumn) => void;
}) {
  const t = useT();
  const ref = useRef<HTMLDivElement>(null);
  const [over, setOver] = useState(false);

  useEffect(() => {
    const element = ref.current;
    if (!element) return;
    return dropTargetForElements({
      element,
      getData: () => ({ column }),
      canDrop: ({ source }) => source.data.kind === "idea",
      onDragEnter: ({ source }) => setOver(source.data.column !== column),
      onDragLeave: () => setOver(false),
      onDrop: () => setOver(false),
    });
  }, [column]);

  const overLimit = column === "validierung" && ideas.length > 3;

  return (
    <section
      ref={ref}
      aria-label={t(columnLabel[column])}
      className={cx(
        "flex min-h-[58vh] flex-col rounded-[20px] p-1.5 transition-[background-color,box-shadow] duration-150",
        over
          ? "bg-strom/12 shadow-[inset_0_0_0_1.5px_rgb(111_157_255/0.55)]"
          : "bg-lane shadow-[inset_0_0_0_1px_rgb(255_255_255/0.04)]",
      )}
    >
      <h2 className="flex items-center gap-2 px-2.5 pt-2.5 pb-3 text-meta font-semibold text-text">
        <span
          className={cx(
            "size-2 rounded-full",
            column === "funke"
              ? "bg-contrast/40"
              : column === "auswahl"
                ? "bg-strom"
                : column === "validierung"
                  ? overLimit
                    ? "bg-bernstein"
                    : "bg-minze"
                  : "bg-silber",
          )}
        />
        {t(columnLabel[column])}
        <span
          className={cx(
            "tabular font-normal",
            overLimit ? "text-bernstein" : "text-text-3",
          )}
        >
          {ideas.length}
        </span>
      </h2>
      <div className="flex flex-col gap-1.5">
        {ideas.map((item) => (
          <PipelineCard
            key={item.id}
            item={item}
            column={column}
            selected={item.num === selectedNum}
            onSelect={onSelect}
            onMove={onMove}
          />
        ))}
      </div>
    </section>
  );
}

const PipelineCard = memo(function PipelineCard({
  item,
  column,
  selected,
  onSelect,
  onMove,
}: {
  item: IdeaListItem;
  column: PipelineColumn;
  selected: boolean;
  onSelect: (num: number) => void;
  onMove: (item: IdeaListItem, target: PipelineColumn) => void;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const [dragging, setDragging] = useState(false);
  const actors = useActors();
  const me = useMe();
  const navigate = useNavigate();
  const owner = item.owner ? actors.byHandle.get(item.owner) : null;

  useEffect(() => {
    const element = ref.current;
    if (!element) return;
    return draggable({
      element,
      getInitialData: () => ({ kind: "idea", num: item.num, column }),
      onDragStart: () => setDragging(true),
      onDrop: () => setDragging(false),
    });
  }, [item.num, column]);

  const t = useT();
  const colIndex = columns.indexOf(column);
  const prevCol = colIndex > 0 ? columns[colIndex - 1] : null;
  const nextCol = colIndex < columns.length - 1 ? columns[colIndex + 1] : null;

  return (
    <div
      ref={ref}
      data-idea-card={item.num}
      aria-current={selected || undefined}
      className={cx(
        "group relative flex cursor-grab flex-col gap-2 rounded-[14px] px-3.5 pt-3 pb-2.5 text-left transition-[opacity,filter,transform] duration-150 ease-out hover-fine:brightness-120 active:cursor-grabbing",
        selected ? "glass-lit" : "glass-tile",
        dragging && "opacity-40",
      )}
    >
      {item.overdueExperiments > 0 && (
        <span
          aria-hidden="true"
          className="edge-glut absolute top-3 bottom-3 left-0 w-[3px] rounded-full"
        />
      )}

      <button
        type="button"
        onClick={() => {
          onSelect(item.num);
          void navigate({
            to: "/ideen/$ref",
            params: { ref: ideaId(item.num) },
          });
        }}
        className="flex flex-col gap-1.5 text-left outline-none focus-visible:outline-solid"
      >
        <div className="flex items-center gap-2">
          <span className="font-mono text-[11.5px] text-text-3">
            {ideaId(item.num)}
          </span>
          {column === "entschieden" && (
            <Chip
              tone={
                item.stage === "bauen"
                  ? "ok"
                  : item.stage === "geparkt"
                    ? "warn"
                    : "danger"
              }
              className="h-5 px-2 text-[11px]"
            >
              {t(stageLabel[item.stage])}
            </Chip>
          )}
          <span className="ml-auto tabular font-mono text-[11.5px] text-text-3">
            ▲ {item.votes}
          </span>
        </div>
        <span className="line-clamp-3 text-[14.5px] leading-[20px] font-semibold break-words text-text">
          {item.title}
        </span>
      </button>

      {item.riskiestAssumption && column !== "entschieden" && (
        <p className="line-clamp-1 text-[12px] text-text-2">
          {item.riskiestAssumption.statement}
        </p>
      )}

      <div className="flex min-h-[22px] items-center gap-2 text-[12px] text-text-3">
        {item.evidence.einsatz > 0 && (
          <span className="font-medium text-minze">
            {t("webIdeas.einsatz", { einsatz: item.evidence.einsatz })}
          </span>
        )}
        {item.runningExperiments > 0 && (
          <span
            className={
              item.overdueExperiments > 0 ? "text-glut-ink" : "text-strom"
            }
          >
            {t("webIdeas.exp", { runningExperiments: item.runningExperiments })}
          </span>
        )}
        <div className="ml-auto flex items-center gap-1.5">
          {prevCol && (
            <button
              type="button"
              title={t("webIdeas.nach", { value: t(columnLabel[prevCol]) })}
              aria-label={t("webIdeas.nach", {
                value: t(columnLabel[prevCol]),
              })}
              onClick={() => onMove(item, prevCol)}
              className="rounded-full px-1.5 py-0.5 text-[11.5px] text-text-3 opacity-0 transition-opacity group-hover:opacity-100 hover-fine:bg-fill-2 hover-fine:text-text pointer-coarse:opacity-100"
            >
              ←
            </button>
          )}
          {nextCol && (
            <button
              type="button"
              title={t("webIdeas.nach", { value: t(columnLabel[nextCol]) })}
              aria-label={t("webIdeas.nach", {
                value: t(columnLabel[nextCol]),
              })}
              onClick={() => onMove(item, nextCol)}
              className="rounded-full px-1.5 py-0.5 text-[11.5px] text-text-3 opacity-0 transition-opacity group-hover:opacity-100 hover-fine:bg-fill-2 hover-fine:text-text pointer-coarse:opacity-100"
            >
              →
            </button>
          )}
          {owner && (
            <Avatar actor={owner} size="xs" me={owner.handle === me.handle} />
          )}
        </div>
      </div>
    </div>
  );
});
