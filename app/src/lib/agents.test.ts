import { expect, it } from 'vitest';
import type { AgentRow } from '../api/core';
import { startable } from './agents';

it('only installed agents that run in a terminal can be started', () => {
  const agent = (id: string, found: boolean) => ({ id, found }) as AgentRow;
  expect(startable(agent('claude', true))).toBe(true);
  expect(startable(agent('claude', false))).toBe(false);
  expect(startable(agent('copilot', true))).toBe(false);
});
