// Git menu and messages (SPEC §8.3): what the window offers depends on what Git reports.
import type { GitInfo, PullOutcome } from '../api/bindings';
import type { MenuItem } from '../components/ui';
import { tr } from './lang';

export interface GitActions { commit: () => void; pull: () => void; compare: () => void; init: () => void; apply: () => void; conflicts: () => void }

export function gitNotice(o: PullOutcome): string {
  return o.kind === 'UpToDate' ? tr('Già aggiornato', 'Already up to date') : o.kind === 'Merged' ? tr('Pull completato', 'Pull complete') : '';
}

export function gitMenuItems(i: GitInfo, a: GitActions): MenuItem[] {
  if (!i.installed) return [{ label: tr('Git non è installato', 'Git is not installed'), onClick: () => {}, disabled: true, title: tr('Installa Git e riavvia l’app', 'Install Git and restart the app') }];
  if (!i.repo) return [{ label: tr('Inizializza Git…', 'Initialize Git…'), onClick: a.init }];
  if (!i.configured) return [{ label: tr('Imposta user.name e user.email in Git', 'Set user.name and user.email in Git'), onClick: () => {}, disabled: true, title: tr('git config --global user.name "…" e user.email "…"', 'git config --global user.name "…" and user.email "…"') }];
  const busy = i.merging || i.conflicts.length > 0;
  return [
    { label: tr('Commit e push…', 'Commit and push…'), onClick: a.commit, disabled: busy },
    { label: 'Pull', onClick: a.pull, disabled: busy || !i.upstream, title: i.upstream ? undefined : tr('Il ramo non ha un ramo remoto', 'The branch has no remote branch') },
    { label: tr('Confronta con…', 'Compare with…'), onClick: a.compare },
    ...(busy ? ['sep' as const, { label: tr('Risolvi conflitti…', 'Resolve conflicts…'), onClick: a.conflicts }] : []),
    ...(i.stash && !busy ? ['sep' as const, { label: tr('Riapplica modifiche messe da parte', 'Reapply the changes set aside'), onClick: a.apply }] : []),
  ];
}
