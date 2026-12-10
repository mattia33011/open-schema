// Git menu and messages (SPEC §8.3): what the window offers depends on what Git reports.
import type { GitInfo, PullOutcome } from '../api/bindings';
import type { MenuItem } from '../components/ui';

export interface GitActions { commit: () => void; pull: () => void; compare: () => void; init: () => void; apply: () => void; conflicts: () => void }

export function gitNotice(o: PullOutcome): string {
  return o.kind === 'UpToDate' ? 'Già aggiornato' : o.kind === 'Merged' ? 'Pull completato' : '';
}

export function gitMenuItems(i: GitInfo, a: GitActions): MenuItem[] {
  if (!i.installed) return [{ label: 'Git non è installato', onClick: () => {}, disabled: true, title: 'Installa Git e riavvia l’app' }];
  if (!i.repo) return [{ label: 'Inizializza Git…', onClick: a.init }];
  if (!i.configured) return [{ label: 'Imposta user.name e user.email in Git', onClick: () => {}, disabled: true, title: 'git config --global user.name "…" e user.email "…"' }];
  const busy = i.merging || i.conflicts.length > 0;
  return [
    { label: 'Commit e push…', onClick: a.commit, disabled: busy },
    { label: 'Pull', onClick: a.pull, disabled: busy || !i.upstream, title: i.upstream ? undefined : 'Il ramo non ha un ramo remoto' },
    { label: 'Confronta con…', onClick: a.compare },
    ...(busy ? ['sep' as const, { label: 'Risolvi conflitti…', onClick: a.conflicts }] : []),
    ...(i.stash && !busy ? ['sep' as const, { label: 'Riapplica modifiche messe da parte', onClick: a.apply }] : []),
  ];
}
