/** The cable gestures as arithmetic on links: what a drop onto a cable, a swap or an unplug
 *  removes, adds and moves. Pure, so the canvas only reads a plan and sends it as one command. */
import type { LinkInfo, NodeTypeInfo } from '#lib/api/control.ts';
import { feeds, seamType, type SlotDtype } from '#lib/api/vocab.ts';

/** One end of a cable: a slot of a node, and the kind it carries. */
export interface End {
	node: string;
	slot: string;
	dtype: string;
	/** An input that takes many cables, in a wire order. */
	multi?: boolean;
}

/** A cable, from its output end to its input end. */
export interface Cable {
	from: End;
	to: End;
}

/** The node that carries one kind onto another plane, and the slots a cable takes through it. */
export interface Converter {
	type: string;
	input: string;
	output: string;
}

/** One step of a plan. `via` names the converter the wire passes through; null is a bare cable. */
export type Edit =
	| { op: 'remove'; link: LinkInfo }
	/** `at` is the wire's place in a multi input's order; absent is last. */
	| { op: 'add'; link: LinkInfo; via: Converter | null; at?: number }
	/** `link` put onto `to`. Where its input stays, it keeps its place in that input's wire order. */
	| { op: 'move'; link: LinkInfo; to: LinkInfo; via: Converter | null };

/** Why a gesture has no plan, as its notice says it. */
export const KINDS_DIFFER = 'the slots carry different data types';
export const ONE_CABLE = 'the slot takes one cable';

/** The seam node from `from` to `to`, when the library has it. The manager owns which type that is. */
export function converter(types: readonly NodeTypeInfo[], from: string, to: string): Converter | null {
	const id = seamType(from as SlotDtype, to as SlotDtype);
	const t = id ? types.find((t) => t.type === id && t.available) : undefined;
	const input = Object.entries(t?.input_slots ?? {}).find(([, d]) => d === from)?.[0];
	const output = Object.entries(t?.output_slots ?? {}).find(([, d]) => d === to)?.[0];
	return t && input && output ? { type: t.type, input, output } : null;
}

/** How `from` reaches `to`: bare, through a converter, or not at all. */
export type Bridge = 'direct' | Converter | null;

export function bridge(types: readonly NodeTypeInfo[], from: string, to: string): Bridge {
	return feeds(from as SlotDtype, to as SlotDtype) ? 'direct' : converter(types, from, to);
}

export const linkOf = (c: Cable): LinkInfo => ({
	node_out: c.from.node,
	slot_out: c.from.slot,
	node_in: c.to.node,
	slot_in: c.to.slot
});

/** The wire `from` to `to`, with a converter where the kinds differ; null when none carries it. */
export function wireEdit(types: readonly NodeTypeInfo[], from: End, to: End): Edit | null {
	const b = bridge(types, from.dtype, to.dtype);
	if (!b) return null;
	return { op: 'add', link: linkOf({ from, to }), via: b === 'direct' ? null : b };
}

/** The cable `c` put on `from` to `to`, with a converter where the kinds differ; null when none
 *  carries it. */
function moveEdit(types: readonly NodeTypeInfo[], c: Cable, from: End, to: End): Edit | null {
	const b = bridge(types, from.dtype, to.dtype);
	if (!b) return null;
	return { op: 'move', link: linkOf(c), to: linkOf({ from, to }), via: b === 'direct' ? null : b };
}

const all = (edits: (Edit | null)[]): Edit[] | null => (edits.every((e) => e !== null) ? (edits as Edit[]) : null);

/** Whether a plan places a converter: what the glow of its cable says. */
export const converts = (edits: readonly Edit[]): boolean => edits.some((e) => e.op !== 'remove' && e.via !== null);

/** A node put into a cable: the cable leaves the node's `output` in the place it held, and its
 *  old source takes the node's `input`. */
export function insertEdits(types: readonly NodeTypeInfo[], cable: Cable, input: End, output: End): Edit[] | null {
	return all([moveEdit(types, cable, output, cable.to), wireEdit(types, cable.from, input)]);
}

/** A cable dragged from `drag` onto `cable`: the cable takes `drag` and keeps its far end. */
export function replaceEdits(types: readonly NodeTypeInfo[], cable: Cable, drag: End, side: 'source' | 'target'): Edit[] | null {
	return all([side === 'source' ? moveEdit(types, cable, drag, cable.to) : moveEdit(types, cable, cable.from, drag)]);
}

/** The cable with its `side` end put on `end`. */
const reseat = (c: Cable, side: 'source' | 'target', end: End): Cable => (side === 'source' ? { from: end, to: c.to } : { from: c.from, to: end });

const endOf = (c: Cable, side: 'source' | 'target'): End => (side === 'source' ? c.from : c.to);

/** Every cable of `cables` on the slot `at`, taken by its `side` end. */
export function cablesAt(cables: readonly Cable[], side: 'source' | 'target', at: { node: string; slot: string }): Cable[] {
	return cables.filter((c) => endOf(c, side).node === at.node && endOf(c, side).slot === at.slot);
}

/** Whether `n` cables may end on the input `to`: an input that is not multi takes one. */
const takes = (to: End, n: number): boolean => n <= 1 || to.multi === true;

/** Every cable on `side` of one slot moved to the slot `to`: an unplug put down on another slot.
 *  Bare cables only. A string says why there is no plan. */
export function moveEdits(moved: readonly Cable[], side: 'source' | 'target', to: End): Edit[] | string {
	if (side === 'target' && !takes(to, moved.length)) return ONE_CABLE;
	const edits = all(
		moved.map((c) => {
			const next = reseat(c, side, to);
			return moveEdit([], c, next.from, next.to);
		})
	);
	return edits ?? KINDS_DIFFER;
}

/** The cables of slots `a` and `b` of one node exchanged, an empty slot included. Every cable
 *  comes off, then goes on: a move of one would push out the cable that waits to move. A cable
 *  whose input stays goes back to its place in that input's wire order. A string says why there
 *  is no plan; null is two empty slots. */
export function swapEdits(cables: readonly Cable[], side: 'source' | 'target', a: End, b: End): Edit[] | string | null {
	const atA = cablesAt(cables, side, a);
	const atB = cablesAt(cables, side, b);
	if (atA.length + atB.length === 0) return null;
	if (side === 'target' && !(takes(b, atA.length) && takes(a, atB.length))) return ONE_CABLE;
	const place = (c: Cable): number | undefined => (side === 'source' && c.to.multi ? cablesAt(cables, 'target', c.to).indexOf(c) : undefined);
	const back = [...atA.map((c) => ({ c: reseat(c, side, b), at: place(c) })), ...atB.map((c) => ({ c: reseat(c, side, a), at: place(c) }))];
	// In rising order of place, so each wire lands where the ones before it have made room.
	back.sort((x, y) => (x.at ?? 0) - (y.at ?? 0));
	const edits = all([
		...[...atA, ...atB].map((c): Edit => ({ op: 'remove', link: linkOf(c) })),
		...back.map(({ c, at }) => {
			const add = wireEdit([], c.from, c.to);
			return add?.op === 'add' && at !== undefined ? { ...add, at } : add;
		})
	]);
	return edits ?? KINDS_DIFFER;
}

/** A cable replaced by the cables an unplug holds: each keeps its fixed end and takes the far
 *  end of `cable` on the loose one. */
export function redirectEdits(types: readonly NodeTypeInfo[], moved: readonly Cable[], side: 'source' | 'target', cable: Cable): Edit[] | null {
	if (side === 'target' && !takes(cable.to, moved.length)) return null;
	return all([
		{ op: 'remove', link: linkOf(cable) },
		...moved.map((c) => (side === 'target' ? moveEdit(types, c, c.from, cable.to) : moveEdit(types, c, cable.from, c.to)))
	]);
}

/** One call of a plan, as the manager's op vocabulary spells it. */
export interface CableOp {
	op: 'link add' | 'link move' | 'link remove';
	payload: Record<string, unknown>;
}

const endpoint = (node: string, slot: string): string => `${node}/${slot}`;
const ends = (l: LinkInfo): { from: string; to: string } => ({ from: endpoint(l.node_out, l.slot_out), to: endpoint(l.node_in, l.slot_in) });

/** A plan as the calls of one `compound`. `place` answers where a converter between two nodes
 *  goes; with none the manager puts it between them. */
export function cableOps(edits: readonly Edit[], place: (a: string, b: string) => [number, number] | undefined = () => undefined): CableOp[] {
	return edits.map((e): CableOp => {
		if (e.op === 'remove') return { op: 'link remove', payload: ends(e.link) };
		const made = e.op === 'move' ? e.to : e.link;
		const convert = e.via ? { convert: true, pos: place(made.node_out, made.node_in) } : {};
		if (e.op === 'add') return { op: 'link add', payload: { ...ends(e.link), at: e.at, ...convert } };
		const to = ends(e.to);
		return { op: 'link move', payload: { ...ends(e.link), new_from: to.from, new_to: to.to, ...convert } };
	});
}

/** One row of the slot popover. */
export interface SlotChoice extends End {
	/** No cable holds it; a list input is always free. */
	free: boolean;
	/** How the cable's end reaches it; null is a slot the cable cannot take. */
	bridge: Bridge;
}

/** The slots of one side of `node` as the popover lists them, against the cable end `peer`. */
export function slotChoices(
	types: readonly NodeTypeInfo[],
	node: { uid: string; input_slots: Record<string, string>; output_slots: Record<string, string>; input_multi?: string[] },
	side: 'input' | 'output',
	peer: End,
	cables: readonly Cable[]
): SlotChoice[] {
	const slots = side === 'input' ? node.input_slots : node.output_slots;
	return Object.entries(slots ?? {}).map(([slot, dtype]) => ({
		node: node.uid,
		slot,
		dtype,
		free:
			side === 'input'
				? (node.input_multi ?? []).includes(slot) || cablesAt(cables, 'target', { node: node.uid, slot }).length === 0
				: cablesAt(cables, 'source', { node: node.uid, slot }).length === 0,
		bridge: side === 'input' ? bridge(types, peer.dtype, dtype) : bridge(types, dtype, peer.dtype)
	}));
}

/** The slot a drop takes with no pick: the first free one the cable can reach, else the first. */
export function defaultInput(choices: readonly SlotChoice[]): SlotChoice | null {
	const able = choices.filter((c) => c.bridge !== null);
	return able.find((c) => c.free) ?? able[0] ?? null;
}

/** The output a drop takes with no pick: the first the cable can reach. An output fans out. */
export function defaultOutput(choices: readonly SlotChoice[]): SlotChoice | null {
	return choices.find((c) => c.bridge !== null) ?? null;
}
