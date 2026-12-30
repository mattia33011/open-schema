// Names as the interface shows them. A database without schemas has one alone, which the files need and
// people never see: it is left out. Like the language, it is one for the whole window.

/** The only schema of a database that has none. */
const ONLY = 'main';
let schemas = true;

/** Whether the database of the open Project has schemas. */
export const showSchemas = (on: boolean): void => { schemas = on; };

export const hasSchemas = (): boolean => schemas;

/** `schema.name…` as it is shown. */
export const shown = (key: string): string => (!schemas && key.startsWith(`${ONLY}.`) ? key.slice(ONLY.length + 1) : key);

/** The schema of a new table when nothing else says it. */
export const defaultSchema = (): string => (schemas ? 'public' : ONLY);
