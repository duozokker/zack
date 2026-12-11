declare function createFileRoute(path: string): (options: object) => unknown;
export const Route = createFileRoute("/example")({
  server: { handlers: {} },
  pendingComponent: () => null,
});
