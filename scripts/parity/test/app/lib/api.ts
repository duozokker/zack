export function opWithEvents(name: string, input: unknown) {
  return { name, input };
}

export { opWithEvents as op, opWithEvents as opQuery };
