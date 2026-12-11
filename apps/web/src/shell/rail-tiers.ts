import { useEffect, useState } from "react";
import type { Tier } from "../tasks/model";

/**
 * Which areas of the rail's project tree are folded, per person (by actor
 * id) on this browser. `<html data-tiers-closed="firma beratung">` hides
 * them. The rail renders `tiersScript(me.id)` just before the tree, so the
 * server names the signed-in person and the first paint shows their folds,
 * even right after someone else used this browser.
 */
const KEY = "zack.railTiers";

export const tiersScript = (actorId: string) =>
  `try{var t=(JSON.parse(localStorage.getItem("${KEY}")||"{}")[${JSON.stringify(actorId)}]||[]),r=document.documentElement;if(t.length)r.dataset.tiersClosed=t.join(" ");else delete r.dataset.tiersClosed}catch(e){}`;

function readAll(): Record<string, Tier[]> {
  try {
    return JSON.parse(localStorage.getItem(KEY) ?? "{}");
  } catch {
    return {};
  }
}

function apply(closed: Tier[]) {
  const root = document.documentElement;
  if (closed.length) root.dataset.tiersClosed = closed.join(" ");
  else delete root.dataset.tiersClosed;
}

export function useClosedTiers(actorId: string) {
  // The server knows nothing about it; the attribute already shows the truth.
  const [closed, setClosed] = useState<Tier[]>([]);
  useEffect(() => {
    const mine = readAll()[actorId] ?? [];
    apply(mine);
    setClosed(mine);
  }, [actorId]);
  const toggle = (tier: Tier) => {
    const next = closed.includes(tier)
      ? closed.filter((t) => t !== tier)
      : [...closed, tier];
    setClosed(next);
    apply(next);
    try {
      localStorage.setItem(
        KEY,
        JSON.stringify({ ...readAll(), [actorId]: next }),
      );
    } catch {
      // The fold still works for this visit.
    }
  };
  return { closed, toggle };
}
