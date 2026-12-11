import { useSuspenseQuery } from "@tanstack/react-query";
import { type Area, placeArea } from "@zack/core/area-definitions";
import { opQuery } from "../lib/api";

export { placeArea };

export const areasQuery = opQuery("area.list", {});

export function useAreas() {
  return useSuspenseQuery(areasQuery).data;
}

export function useAreaOn(area: Area) {
  return useAreas().some((item) => item.id === area && item.enabled);
}

export function usePlaceVisible() {
  const areas = useAreas();
  return (path: string) => {
    const area = placeArea(path);
    return !area || areas.some((item) => item.id === area && item.enabled);
  };
}
