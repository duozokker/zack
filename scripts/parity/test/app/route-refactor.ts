declare function createFileRoute(path: string): (options: object) => unknown;
const display = {
  errorComponent: () => null,
};
export const Route = createFileRoute("/example")({
  ...display,
});
