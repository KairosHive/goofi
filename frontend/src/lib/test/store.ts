/** A graph store on a fake control, and the snapshots the manager sends it. */
import type { GraphSnapshot, NodeTypeInfo } from '$lib/api/control';
import { GraphStore } from '$lib/stores/graph.svelte';
import { FakeControl } from './fakeControl';
import { seed, type DocSeed } from './docSeed';
import { typeInfo } from './typeInfo';

/** A `hello` or `graph_replaced` snapshot of session `sess1` with an idle recorder, overridden
 * where a test cares. */
export function snapshot(over: Partial<GraphSnapshot> = {}): GraphSnapshot {
	return {
		runtime: {},
		save_path: null,
		unsaved_changes: false,
		instance_id: 'sess1',
		doc_version: 0,
		viewpoint: null,
		record: { running: false, folder: null, elapsed: null, streams: [], error: null },
		...over
	};
}

/** A palette row for `type` with one `in` and one `out` ARRAY slot. */
export function arrayType(type: string, over: Partial<NodeTypeInfo> = {}): NodeTypeInfo {
	return typeInfo({ type, input_slots: { in: 'ARRAY' }, output_slots: { out: 'ARRAY' }, ...over });
}

/** A store whose replica is seeded empty; `types` is its palette and `hello` its first snapshot
 * when given. A first hello resets the replica, so it goes out before the seed. */
export function boot(types?: NodeTypeInfo[], hello?: Partial<GraphSnapshot>): { fc: FakeControl; g: GraphStore; d: DocSeed } {
	const fc = new FakeControl();
	const g = new GraphStore(fc);
	if (hello) fc.emit({ event: 'hello', payload: snapshot(hello) });
	const d = seed(fc);
	if (types) g.nodeTypes = types;
	return { fc, g, d };
}
