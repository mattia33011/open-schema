// The databases as the core describes them: a test in crates/core/tests/dialect.rs keeps the file up to date.
import type { DialectInfo } from '../api/bindings';
import known from './dialects.json' with { type: 'json' };

export const [POSTGRES, SQLITE] = known as DialectInfo[];
