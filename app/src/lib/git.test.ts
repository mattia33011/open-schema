import { describe, expect, it, vi } from 'vitest';
import type { GitInfo } from '../api/bindings';
import { gitMenuItems, gitNotice } from './git';

const info = (o: Partial<GitInfo> = {}): GitInfo => ({ installed: true, repo: true, user_name: 'a', user_email: 'a@x', configured: true, branch: 'main', upstream: 'origin/main', ahead: 0, behind: 0, remotes: ['origin'], changed: [], conflicts: [], merging: false, stash: false, ...o });
const act = () => ({ commit: vi.fn(), pull: vi.fn(), compare: vi.fn(), init: vi.fn(), apply: vi.fn(), conflicts: vi.fn() });
const labels = (i: GitInfo) => gitMenuItems(i, act()).map((m) => (m === 'sep' ? '-' : (m.label as string)));

describe('gitMenuItems', () => {
  it('only suggests what is missing', () => {
    for (const i of [info({ installed: false }), info({ configured: false })]) gitMenuItems(i, act()).forEach((m) => m !== 'sep' && m.onClick());
    expect(labels(info({ installed: false }))).toEqual(['Git non è installato']);
    const a = act();
    const [init] = gitMenuItems(info({ repo: false, configured: false }), a);
    expect(init !== 'sep' && init.label).toBe('Inizializza Git…');
    if (init !== 'sep') init.onClick();
    expect(a.init).toHaveBeenCalled();
    expect(labels(info({ configured: false }))).toEqual(['Imposta user.name e user.email in Git']);
  });
  it('offers commit, pull and compare when ready', () => {
    const a = act();
    const items = gitMenuItems(info(), a);
    expect(items.map((m) => (m === 'sep' ? '-' : m.label))).toEqual(['Commit e push…', 'Pull', 'Confronta con…']);
    items.forEach((m) => m !== 'sep' && m.onClick());
    expect([a.commit, a.pull, a.compare].every((f) => f.mock.calls.length === 1)).toBe(true);
    const pull = gitMenuItems(info({ upstream: null }), a)[1];
    expect(pull !== 'sep' && pull.disabled).toBe(true);
    expect(pull !== 'sep' && pull.title).toMatch(/remoto/);
  });
  it('blocks commit and pull while a merge is open, and offers the conflicts', () => {
    const l = labels(info({ merging: true, stash: true }));
    expect(l).toEqual(['Commit e push…', 'Pull', 'Confronta con…', '-', 'Risolvi conflitti…']);
    const items = gitMenuItems(info({ conflicts: [{ path: 'a', code: 'UU' }] }), act());
    expect(items.slice(0, 2).every((m) => m !== 'sep' && m.disabled)).toBe(true);
  });
  it('offers the stash after the merge is done', () => {
    const a = act();
    const items = gitMenuItems(info({ stash: true }), a);
    const last = items[items.length - 1];
    expect(last !== 'sep' && last.label).toBe('Riapplica modifiche messe da parte');
    if (last !== 'sep') last.onClick();
    expect(a.apply).toHaveBeenCalled();
  });
});

describe('gitNotice', () => {
  it('says what the pull did', () => {
    expect(gitNotice({ kind: 'UpToDate' })).toBe('Già aggiornato');
    expect(gitNotice({ kind: 'Merged' })).toBe('Pull completato');
    expect(gitNotice({ kind: 'Dirty' })).toBe('');
  });
});
