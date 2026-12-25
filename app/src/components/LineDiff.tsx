import { lineDiff } from '../lib/lineDiff';
import { tr } from '../lib/lang';

/** A unified diff of two texts, like `git diff`: line numbers, +/− marks, equal runs folded. */
export function LineDiff({ before, after }: { before: string | null; after: string | null }) {
  const lines = lineDiff(before, after);
  return (
    <div className="linediff mono" role="group" aria-label={tr('Differenze', 'Differences')}>
      {lines.map((l, i) => l.kind === 'gap'
        ? <div key={i} className="ld gap"><span className="no" /><span className="no" /><span className="mk" /><span className="tx">… {l.text} {l.text === '1' ? tr('riga uguale', 'equal line') : tr('righe uguali', 'equal lines')}</span></div>
        : (
          <div key={i} className={`ld ${l.kind}`}>
            <span className="no">{l.a ?? ''}</span><span className="no">{l.b ?? ''}</span>
            <span className="mk" aria-label={l.kind === 'add' ? tr('aggiunta', 'added') : l.kind === 'del' ? tr('rimossa', 'removed') : undefined}>{l.kind === 'add' ? '+' : l.kind === 'del' ? '−' : ' '}</span>
            <span className="tx">{l.text}</span>
          </div>
        ))}
    </div>
  );
}
