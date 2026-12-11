import { useNavigate } from "@tanstack/react-router";
import {
  createContext,
  type ReactNode,
  useCallback,
  useContext,
  useMemo,
  useState,
} from "react";
import type { TaskCard } from "../tasks/model";

export type PickerKind = "assignee" | "project" | "priority" | "plan" | "due";
type PickerRequest = { kind: PickerKind; task: TaskCard };
type ComposerSeed = {
  project?: string;
  side?: TaskCard["side"];
  pinnwand?: boolean;
  audio?: File;
  /** Opened via keyboard shortcut: no opening animation. */
  instant?: boolean;
};

type ShellState = {
  paletteOpen: boolean;
  setPaletteOpen: (open: boolean) => void;
  winCaptureOpen: boolean;
  setWinCaptureOpen: (open: boolean) => void;
  composer: ComposerSeed | null;
  openComposer: (seed?: ComposerSeed) => void;
  closeComposer: () => void;
  helpOpen: boolean;
  setHelpOpen: (open: boolean) => void;
  picker: PickerRequest | null;
  openPicker: (kind: PickerKind, task: TaskCard) => void;
  closePicker: () => void;
  /** The task a page has selected; palette actions apply to it. */
  selected: TaskCard | null;
  setSelected: (task: TaskCard | null) => void;
};

const Context = createContext<ShellState | null>(null);

/** Global UI state of the shell: overlays and the selected task. */
export function ShellProvider({ children }: { children: ReactNode }) {
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [winCaptureOpen, setWinCaptureOpen] = useState(false);
  const [composer, setComposer] = useState<ComposerSeed | null>(null);
  const openComposer = useCallback(
    (seed: ComposerSeed = {}) => setComposer(seed),
    [],
  );
  const [helpOpen, setHelpOpen] = useState(false);
  const [picker, setPicker] = useState<PickerRequest | null>(null);
  const [selected, setSelected] = useState<TaskCard | null>(null);
  const value = useMemo<ShellState>(
    () => ({
      paletteOpen,
      setPaletteOpen,
      winCaptureOpen,
      setWinCaptureOpen,
      composer,
      openComposer,
      closeComposer: () => setComposer(null),
      helpOpen,
      setHelpOpen,
      picker,
      openPicker: (kind, task) => setPicker({ kind, task }),
      closePicker: () => setPicker(null),
      selected,
      setSelected,
    }),
    [
      paletteOpen,
      winCaptureOpen,
      composer,
      openComposer,
      helpOpen,
      picker,
      selected,
    ],
  );
  return <Context.Provider value={value}>{children}</Context.Provider>;
}

export function useShell() {
  const value = useContext(Context);
  if (!value) throw new Error("useShell must be used inside the app shell.");
  return value;
}

/** Opens a task in the side panel on the current page (`?t=12`). */
export function useOpenTask() {
  const navigate = useNavigate();
  return useCallback(
    (num: number | undefined) =>
      void navigate({
        to: ".",
        search: (previous: Record<string, unknown>) => ({
          ...previous,
          t: num,
        }),
        replace: num === undefined,
        resetScroll: false,
      }),
    [navigate],
  );
}
