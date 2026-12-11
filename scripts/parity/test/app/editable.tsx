export const field = (
  <input
    onKeyDown={(event) => {
      if (event.key === "g") event.stopPropagation();
    }}
  />
);
export const button = (
  <button
    type="button"
    onKeyDown={(event) => {
      if (event.key === " ") event.preventDefault();
    }}
  />
);
let prefix = "";
export const typeahead = (
  <button
    type="button"
    onKeyDown={(event) => {
      if (event.key.length === 1) prefix += event.key;
      event.currentTarget.title = prefix;
    }}
  />
);
