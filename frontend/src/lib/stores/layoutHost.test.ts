/** The workspace store as a replica: every gesture leaves as a layout command, nothing edits the
 * arrangement locally, and the viewpoint never leaves as one. */
import { describe, expect, it, beforeEach } from 'vitest';
import { workspace, type Workspace } from 'panelty';
import { FakeControl } from '#lib/test/fakeControl.ts';
import { goofiLayoutHost } from './layoutHost';
import { history } from './history.svelte';

/** The manager's default arrangement, plus a row split on demand — as the replica reads it off the
 * document, which is the shape the panel system draws. */
function oneTab(): Workspace[] {
	return [
		{
			id: 'tab-1',
			name: 'Tab 1',
			root: { kind: 'panel', id: 'panel-2', panelType: 'node-editor' }
		}
	];
}
function split(): Workspace[] {
	return [
		{
			id: 'tab-1',
			name: 'Tab 1',
			root: {
				kind: 'split',
				id: 'split-4',
				direction: 'row',
				sizes: [0.6, 0.4],
				children: [
					{ kind: 'panel', id: 'panel-2', panelType: 'node-editor' },
					{ kind: 'panel', id: 'panel-3', panelType: 'console' }
				]
			}
		}
	];
}

/** One tab holding one panel — the shape every extra tab in these scenarios takes. */
function tab(id: string, name: string, panelId: string, panelType: string): Workspace {
	return { id, name, root: { kind: 'panel', id: panelId, panelType } };
}

let fc: FakeControl;

function boot(tabs: Workspace[] = oneTab()): ReturnType<typeof workspace> {
	fc = new FakeControl();
	const ws = workspace();
	// The store's own seam is the HOST, and goofi's host is what turns a gesture into an op — so
	// these scenarios drive the real one and still assert what reaches the wire.
	ws.configureHost(goofiLayoutHost({ control: () => fc }));
	// The store is a module singleton, so a drag a previous test armed would still be drawing:
	// committing a split that is not the drag's discards it, which is what an abandoned one does.
	ws.commitResize('#none');
	// The focus is the singleton's too: emptied, the sync below lands it on the page's first panel.
	ws.setActive('');
	// Through the generation boundary first, the way a real session starts (`_replaceSnapshot`:
	// reset, then the manager's document). Without it the store carries the previous test's name
	// claims into this one, and the next claimed tab name depends on which tests ran before.
	ws.syncFromDoc([]);
	ws.syncFromDoc(tabs);
	return ws;
}

/** Drain every pending microtask — a command's reply and whatever its `.then` does with it. */
const settle = async (): Promise<void> => {
	for (let i = 0; i < 16; i++) await Promise.resolve();
};

/** The ops sent since boot, as `[op, payload]` pairs. */
function sent(): Array<[string, Record<string, unknown>]> {
	return fc.recordedCalls().map((c) => [c.op, c.payload]);
}

beforeEach(() => history().reset());

describe('a frozen gesture is a layout command', () => {
	it('splits through layout panel add, carrying the SIDE the drag went', async () => {
		// The panel system raises an axis and a half; the op takes one word for the pair, so the two
		// cannot disagree on the way over.
		const ws = boot();
		ws.split('panel-2', 'column', true, 0.25);
		await Promise.resolve();
		expect(sent()).toEqual([['layout panel add', { beside: 'panel-2', side: 'top', ratio: 0.25 }]]);
	});

	it('brings a fresh tab forward off the ids the manager minted, once they arrive', async () => {
		const ws = boot();
		fc.setCallResult('layout panel add', { tab: 'tab-3', id: 'panel-4' });
		ws.addTab();
		await settle();
		expect(ws.state.activeWorkspaceId, 'not before the tab exists to draw').toBe('tab-1');
		ws.syncFromDoc([...oneTab(), tab('tab-3', 'Tab 2', 'panel-4', 'node-editor')]);
		expect(ws.state.activeWorkspaceId).toBe('tab-3');
		expect(ws.activePanelId).toBe('panel-4');
	});

	it('…and forward all the same when the delta BEATS the answer', async () => {
		// The two race, and a `place_panel` that also types its panel is two round trips wide — long
		// enough that the tab is usually drawn before the ids come back.
		const ws = boot();
		fc.setCallResult('layout panel add', { tab: 'tab-3', id: 'panel-4' });
		ws.addTab('variables');
		ws.syncFromDoc([...oneTab(), tab('tab-3', 'Tab 2', 'panel-4', 'variables')]);
		expect(ws.state.activeWorkspaceId, 'not off a delta alone — the ids are still in flight').toBe(
			'tab-1'
		);
		await settle();
		expect(ws.state.activeWorkspaceId).toBe('tab-3');
		expect(ws.activePanelId).toBe('panel-4');
	});

	it('moves a dragged panel with ONE op, so the drop is one undo step', async () => {
		const ws = boot(split());
		ws.dragging = { kind: 'panel', workspaceId: 'tab-1', panelId: 'panel-3' };
		ws.dropOn({ panel: 'panel-2', direction: 'column', placeBefore: false });
		await Promise.resolve();
		expect(sent()).toEqual([
			['layout move', { entry: 'panel-3', beside: 'panel-2', side: 'bottom' }]
		]);
		expect(ws.dragging, 'the drag is spent either way').toBeNull();
	});

	it('tears a panel onto the tab bar as one page built around it', async () => {
		// The same MOVE as a drop onto a panel — the landing is a place that does not exist yet, which
		// is the only thing that makes it a second op rather than a second method.
		const ws = boot(split());
		ws.dragging = { kind: 'panel', workspaceId: 'tab-1', panelId: 'panel-3' };
		ws.dropOn({ newTab: 0 });
		await settle();
		expect(sent()).toEqual([['layout move', { entry: 'panel-3', index: 0 }]]);
		// A delta that is not this move's own — a peer editing the graph — must not spend the wait:
		// the panel is still drawn on the tab it is LEAVING, and settling for that tab would leave the
		// torn-off one behind the old one for good.
		ws.syncFromDoc(split());
		expect(ws.activePanelId, 'nothing has moved yet, so nothing is followed').toBe('panel-2');
		ws.syncFromDoc([tab('tab-9', 'Tab 2', 'panel-3', 'console'), ...oneTab()]);
		expect(ws.state.activeWorkspaceId, 'and the tab it built comes forward').toBe('tab-9');
		expect(ws.activePanelId).toBe('panel-3');
	});
});

describe('a resize drag previews each move and commits once', () => {
	it('previews each move under the split\'s key, and sends one op when the pointer lifts', async () => {
		const ws = boot(split());
		ws.resize('split-4', 0, 0.1);
		ws.resize('split-4', 0, 0.05);
		await Promise.resolve();
		expect(sent(), 'a command per pointermove is exactly what this replaces').toEqual([]);
		expect(fc.previews.map((p) => p.key)).toEqual(['split split-4', 'split split-4']);
		const drawn = fc.previews[1].payload.fraction as number[];
		expect(drawn[0], 'the moves accumulate').toBeCloseTo(0.75, 6);

		const root = ws.active.root;
		if (root.kind !== 'split') throw new Error('expected a split');
		expect(root.sizes[0], 'the tree holds no override: the manager\'s echo is what draws').toBeCloseTo(0.6, 6);

		ws.commitResize('split-4');
		await Promise.resolve();
		expect(sent()).toHaveLength(1);
		const [op, payload] = sent()[0];
		expect(op).toBe('layout split edit');
		expect(payload).toMatchObject({ split: 'split-4' });
		const fractions = payload.fraction as number[];
		expect(fractions[0]).toBeCloseTo(0.75, 6);
		expect(fractions[1]).toBeCloseTo(0.25, 6);
	});
});

describe('viewpoint stays here', () => {
	it('routes a sub-patch write to the viewpoint, never to a layout op', async () => {
		const ws = boot();
		ws.setPanelState('panel-2', { subpatchPath: '/inst0' }, 'navigation');
		await Promise.resolve();
		expect(sent(), 'entering a sub-patch is a look, not an edit').toEqual([]);
		expect(ws.viewpoint().paths).toEqual({ 'panel-2': '/inst0' });
		const root = ws.active.root;
		expect(root.kind === 'panel' && root.state).toEqual({ subpatchPath: '/inst0' });
	});

	it('selects a tab and maximizes without sending anything, and each page keeps its own', async () => {
		const two = [...split(), tab('tab-7', 'Second', 'panel-8', 'console')];
		const ws = boot(two);
		ws.selectTab('tab-7');
		ws.toggleMaximize('panel-8');
		await Promise.resolve();
		expect(sent()).toEqual([]);
		expect(ws.state.activeWorkspaceId).toBe('tab-7');
		expect(ws.viewpoint().tab).toBe('tab-7');

		// A maximize belongs to the PAGE it happened on: looking at another tab does not end it.
		ws.selectTab('tab-1');
		expect(ws.maximizedPanelId, 'the other page is showing its layout').toBeNull();
		ws.toggleMaximize('panel-3');
		expect(ws.maximizedPanelId).toBe('panel-3');
		ws.selectTab('tab-7');
		expect(ws.maximizedPanelId, 'and page 7 is as it was left').toBe('panel-8');
		ws.selectTab('tab-1');
		expect(ws.maximizedPanelId, 'so is page 1').toBe('panel-3');

		// Still this client's alone: two pages maximized, and not one byte of it on the wire or in
		// the viewpoint the manager stores and rides into the `.gfi`.
		expect(sent()).toEqual([]);
		expect(Object.keys(ws.viewpoint()).sort()).toEqual(['panel', 'paths', 'tab']);
	});
});

describe('the manager owns the undo step', () => {
	it('records exactly one entry per accepted command, and none for a refusal', async () => {
		const ws = boot(split());
		ws.close('panel-3');
		await Promise.resolve();
		expect(fc.undoStack).toHaveLength(1);

		fc.failNext('layout remove');
		ws.close('panel-2');
		await Promise.resolve();
		await Promise.resolve();
		expect(fc.undoStack, 'a refused op is no step').toHaveLength(1);
	});
});
