import { describe, it, expect } from 'vitest';
import { ROOT_ID } from '$lib/editor/subpatchScene';
import { arrayType, boot } from '$lib/test/store';

describe('root-as-scope: ROOT is the canvas, and no record is it', () => {
	it('a top-level record NAMES the root scope, and ROOT itself resolves to no node', () => {
		// The catalog makes the doc authoritative for node + scope identity (see the node cutover).
		const { g, d } = boot([arrayType('Buffer')]);
		d.node('m1', 'Buffer', 'buffer0');

		expect(g.nodeById('m1')!.scope).toBe(ROOT_ID); // a record with no `scope` is drawn at ROOT
		expect(g.nodeById(ROOT_ID)).toBe(null); // …and the sentinel names no record
	});

	it('restartNode respawns in place via the restart_node RPC (keeps scope, no cascade)', async () => {
		const { fc, g } = boot();

		await g.restartNode('m1');

		const calls = fc.recordedCalls();
		expect(calls.some((c) => c.op === 'node restart' && c.payload.node === 'm1')).toBe(true);
		// must NOT do the old remove+add dance — that lands a member back at ROOT and, for a
		// SHARED member, mirror-removes it across siblings (post Bug-C).
		expect(calls.some((c) => c.op === 'node remove')).toBe(false);
		expect(calls.some((c) => c.op === 'node add')).toBe(false);
	});
});
