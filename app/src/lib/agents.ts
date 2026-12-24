import type { AgentRow } from '../api/core';

/** Agents that can run in the terminal: installed, and not Copilot, whose command opens VS Code. */
export const startable = (a: AgentRow) => a.found && a.id !== 'copilot';
