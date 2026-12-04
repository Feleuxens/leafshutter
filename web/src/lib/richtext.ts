// The intro paragraph: plain text with line breaks and links, nothing else.
// Links are written as [label](address) or as a bare address; only http(s)
// addresses and paths on this site become links.
export type Piece =
  { text: string } | { text: string; href: string; external: boolean } | { br: true };

const LINK =
  /\[([^\]\n]{1,200})\]\(((?:https?:\/\/|\/)[^\s)]+)\)|(https?:\/\/[^\s<>()]+[^\s<>().,;:!?'"])/gi;

export function richText(text: string): Piece[] {
  const pieces: Piece[] = [];
  const lines = text.replace(/\r\n?/g, '\n').split('\n');
  lines.forEach((line, i) => {
    if (i > 0) pieces.push({ br: true });
    let last = 0;
    for (const m of line.matchAll(LINK)) {
      const at = m.index ?? 0;
      if (at > last) pieces.push({ text: line.slice(last, at) });
      const href = m[2] ?? m[3];
      const label = m[1] ?? m[3];
      if (href.startsWith('//')) {
        pieces.push({ text: m[0] });
      } else {
        pieces.push({ text: label, href, external: /^https?:/i.test(href) });
      }
      last = at + m[0].length;
    }
    if (last < line.length) pieces.push({ text: line.slice(last) });
  });
  return pieces;
}
