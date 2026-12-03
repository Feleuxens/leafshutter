// The visibility of an album at a glance. Shows the level that applies; when
// a parent album makes it stricter than its own setting, the title says so.
import type { Level } from '../../admin/albums';

interface Props {
  effective: Level;
  own?: Level | null;
  labels: Record<Level, string>;
  inherited: string;
}

export function LevelBadge({ effective, own, labels, inherited }: Props) {
  const differs = own && own !== effective;
  const title = differs
    ? inherited.replace('{own}', labels[own]).replace('{effective}', labels[effective])
    : undefined;
  return (
    <span className={`ls-level ls-level--${effective}`} title={title}>
      {labels[effective]}
      {differs && <span aria-hidden="true">*</span>}
      {differs && <span className="ls-visually-hidden">. {title}</span>}
    </span>
  );
}
