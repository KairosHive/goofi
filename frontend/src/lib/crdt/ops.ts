/** The replica delta: path operations, the browser half of `goofi_bridge::doc`. A path descends
 * the document's maps, `[root, key, …]`; a `put` sets the value there and a `del` removes it. */
import type { JsonValue, Op } from '#lib/api/generated.ts';

export type { Op };
export type Obj = Record<string, unknown>;

export const isObj = (v: unknown): v is Obj => v !== null && typeof v === 'object' && !Array.isArray(v);
export const obj = (v: unknown): Obj => (isObj(v) ? v : {});

/** What `target` itself holds at `key`. A key is a name a user gave (a variable group, a plugin's
 * entry), and `__proto__` or `toString` is one: read plainly, it answers the prototype's. */
const own = (target: Obj, key: string): unknown => (Object.hasOwn(target, key) ? target[key] : undefined);

/** Give `map` the entry `key`, and answer the map that holds it. A plain write to `__proto__` sets
 * the prototype, and a state proxy cannot add a key its prototype answers (`toString`), so such a
 * key lands with its whole map: a new one at `at` in `up`, the map's parent. */
function add(up: Obj, at: string, map: Obj, key: string, value: unknown): Obj {
	if (Object.hasOwn(map, key) || !(key in map)) {
		map[key] = value;
		return map;
	}
	up[at] = { ...map, [key]: value };
	return up[at] as Obj;
}

/** Apply `ops` into `target`, in place. A `put` makes the maps on its way and lands LEAF by leaf,
 * so a reader of a leaf it did not move never re-runs; a `del` of what is absent is nothing. */
export function applyOps(target: Obj, ops: Op[]): void {
	for (const op of ops) {
		const last = op.path[op.path.length - 1];
		// The root's keys are goofi's own names, so the root is its own parent in name alone.
		let [up, at, cur]: [Obj, string, Obj | null] = [target, '', target];
		for (const seg of op.path.slice(0, -1)) {
			if (!isObj(own(cur, seg))) {
				if (op.op === 'del') {
					cur = null;
					break;
				}
				cur = add(up, at, cur, seg, {});
			}
			[up, at, cur] = [cur, seg, own(cur, seg) as Obj];
		}
		if (!cur) continue;
		if (op.op === 'put') assign(up, at, cur, last, op.value);
		else delete cur[last];
	}
}

/** Make `target[key]` equal `value`, writing only the leaves that differ. A map whose keys moved
 * lands whole: a state proxy keeps the order its keys were born in, whatever is deleted and put
 * back, so the manager's order, which a list shows, takes a new object. */
function assign(up: Obj, at: string, target: Obj, key: string, value: unknown): void {
	const held = own(target, key);
	// A map that gains a key its prototype answers lands whole too: `add` would replace it mid-walk.
	if (isObj(held) && isObj(value) && keepsOrder(held, value) && Object.keys(value).every((k) => Object.hasOwn(held, k) || !(k in held))) {
		for (const k of Object.keys(held)) if (!Object.hasOwn(value, k)) delete held[k];
		for (const [k, v] of Object.entries(value)) assign(target, key, held, k, v);
		return;
	}
	// An array or a scalar lands whole, and only when it moved: an equal one left alone keeps
	// its readers asleep.
	if (held !== value && JSON.stringify(held) !== JSON.stringify(value)) add(up, at, target, key, value);
}

/** Whether per-key ops on `before` leave its keys in `after`'s order. */
export function keepsOrder(before: Obj, after: Obj): boolean {
	const kept = Object.keys(before).filter((k) => Object.hasOwn(after, k));
	const added = Object.keys(after).filter((k) => !Object.hasOwn(before, k));
	return [...kept, ...added].join('\0') === Object.keys(after).join('\0');
}
