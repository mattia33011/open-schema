import { useCallback, useEffect, useRef, useState } from 'react';
import { core, errorText, type CompareView } from '../api/core';

/** Reads the given schemas of the database ([] = all) and compares them with the Project (`compare_run`); `reload` does it again. */
export function useCompare(id: string, schemas: string[], onLoaded: (v: CompareView) => void) {
  const [cv, setCv] = useState<CompareView>();
  const [error, setError] = useState<string>();
  const [at, setAt] = useState(() => new Date());
  const loaded = useRef(onLoaded);
  useEffect(() => { loaded.current = onLoaded; });
  const read = useCallback(() => core.compare(id, schemas).then((v) => { setCv(v); setAt(new Date()); loaded.current(v); }, (e) => setError(errorText(e))), [id, schemas]);
  useEffect(() => { void read(); }, [read]);
  const reload = () => { setCv(undefined); setError(undefined); return read(); };
  return { cv, error, setError, at, reload };
}
