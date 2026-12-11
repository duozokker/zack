export function useTaskActions() {
  function run(args: { name: string; input: unknown }) {
    return args;
  }
  return { run };
}
