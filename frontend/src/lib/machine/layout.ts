/** The machine canvas's geometry and colours in FLOW units: a card's width is fixed, so a dot's
 * dock is known before the card is measured. */
import type { Node } from '@xyflow/svelte';

/** A state card's width. */
export const CARD_W = 240;
/** A card's height: its band, its name and the line that sums up its decision. `canvas.rs` places
 * cards by the same footprint. */
export const CARD_H = 96;
/** How far down a card its name's row sits: the band, then half the title. */
export const TITLE_Y = 27;
/** Where resting dots sit along a card's top edge: the first dot's centre, and the step. */
export const DOCK = { x: 20, step: 26 } as const;
/** A dot's diameter in flow units. */
export const DOT = 22;

/** The score's geometry in px: the gutter its row heads sit in, the narrowest column, the fewest
 * px a second of interval takes (the sheet scrolls sooner than the columns lose their proportion),
 * the head above the rows, a row's height, and the column that adds a state. */
export const SCORE = { gutter: 112, minColumn: 56, second: 72, head: 54, row: 76, add: 36 } as const;

/** Where a card sits and how big it is, from the flow node Svelte Flow holds for it. */
export function cardBox(nodes: Node[], id: string): { x: number; y: number; w: number; h: number } | null {
	const n = nodes.find((n) => n.id === id);
	if (!n) return null;
	return { x: n.position.x, y: n.position.y, w: n.measured?.width ?? CARD_W, h: n.measured?.height ?? CARD_H };
}

/** The colours playheads are born with, by their index among the machine's. */
const PALETTE = ['#f59e0b', '#38bdf8', '#a3e635', '#f472b6', '#c084fc', '#fb7185', '#34d399', '#facc15'];

/** A colour as a style may hold it: hex of 3, 4, 6 or 8 digits, or a plain colour name. The same
 * rule the server applies to a guest's write. */
const PLAIN_COLOUR = /^(#([0-9a-f]{3,4}|[0-9a-f]{6}|[0-9a-f]{8})|[a-z]{1,24})$/i;

/** A playhead's colour: its own, or the palette's by `index` when it has none. One that is not
 * plainly a colour gets the palette's too: it is written into a style, where a value that goes on
 * past the colour could make this page fetch whatever a patch names. */
export function dotColor(color: string, index: number): string {
	return PLAIN_COLOUR.test(color) ? color : PALETTE[index % PALETTE.length];
}
