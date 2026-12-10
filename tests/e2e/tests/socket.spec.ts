// The seam: the frontend's socket client and the backend's document, in a real browser. `goofi-tests`
// proves the ops against the manager; this proves that what the client issues lands once.
// The oracle is a raw `/control` socket of the test's own, not the page's replica.

import { test, expect, type Browser, type Page } from '@playwright/test';
import { appReady, resetPatch, setPanelType, splitRight, openApp } from '../lib/app';
import {
	armSocketControl,
	backendDoc,
	rawCall,
	backendNodes,
	dropSocket,
	reachesManager,
	replicaNodes,
	restoreSocket
} from '../lib/raw';
import {
	addLink,
	addNode,
	addReadyNode,
	addVariable,
	dropOnRow,
	nodeParams,
	nodes,
	redo,
	renameNode,
	selectNode,
	selectedCount,
	undo,
	updateParam,
	waitForNode
} from '../lib/goofi';

/** Whether the platform clipboard holds a goofi payload naming `uid` — the observable a copy is
 * finished by, since the manager is asked for the subtree before anything is written. */
async function clipboardHolds(page: Page, uid: string): Promise<boolean> {
	return page.evaluate(async (u) => {
		try {
			const text = await navigator.clipboard.readText();
			return text.includes('__goofi_clip__') && text.includes(u);
		} catch {
			return false;
		}
	}, uid);
}

/** The replica and the manager hold the same uids. Polled: the replica lags by a round trip. */
async function expectAgreement(page: Page, what: string): Promise<string[]> {
	let last: { replica: string[]; backend: string[] } = { replica: [], backend: [] };
	await expect
		.poll(
			async () => {
				last = { replica: await replicaNodes(page), backend: await backendNodes(page) };
				return JSON.stringify(last.replica) === JSON.stringify(last.backend);
			},
			{ message: `${what}: replica and manager hold the same nodes` }
		)
		.toBe(true);
	return last.backend;
}

test.describe('the control socket', () => {
	test('what the client issues lands once, and the manager agrees after each', async ({
		page
	}) => {
		await page.addInitScript(() => {
			const Native = window.WebSocket;
			(window as any).__paramSockets = [];
			(window as any).__paramFrames = 0;
			window.WebSocket = class extends Native {
				constructor(url: string | URL, protocols?: string | string[]) {
					super(url, protocols);
					if (String(url).includes('/params/')) {
						(window as any).__paramSockets.push(this);
						this.addEventListener('message', () => (window as any).__paramFrames++);
					}
				}
			};
		});
		await openApp(page);
		try {
			await test.step('a fresh tab is synced, and both halves hold nothing', async () => {
				expect(await page.evaluate(() => (window as any).goofi.query.docSynced())).toBe(true);
				expect(await expectAgreement(page, 'at rest')).toEqual([]);
			});

			let osc = '';
			await test.step('an added node reaches the manager, and reaches it once', async () => {
				osc = await addReadyNode(page, 'LFO');
				const uids = await expectAgreement(page, 'after add_node');
				expect(uids, 'one op, one node — an echo applied twice would show here').toEqual([osc]);
			});

			let buf = '';
			await test.step('a second node and a link between them', async () => {
				buf = await addReadyNode(page, 'Buffer', [280, 0]);
				await addLink(page, osc, 'out', buf, 'input');
				await expect
					.poll(async () => Object.keys((await backendDoc(page)).links).length, {
						message: 'the link reached the manager'
					})
					.toBe(1);
				await expect
					.poll(() => page.evaluate(() => (window as any).goofi.query.graph().links.length))
					.toBe(1);
			});

			await test.step('a refusal no caller handles is the app’s notice', async () => {
				await page.evaluate((u) => void (window as any).goofi.commands.renameNode(u, 'not a name'), buf);
				await expect(page.getByTestId('toast')).toContainText('name');
				// The notice also leaves by itself: dismiss what is there, and wait on no element.
				await page.getByTestId('toast').evaluateAll((els) => els.forEach((el) => (el as HTMLElement).click()));
				await expect(page.getByTestId('toast')).toHaveCount(0);
			});

			await test.step('a param edit round-trips to the manager’s own document', async () => {
				await updateParam(page, osc, 'lfo', 'amplitude', 0.42);
				await expect
					.poll(async () => (await backendDoc(page)).nodes[osc].params.lfo.amplitude.value)
					.toBeCloseTo(0.42, 5);
				// Polled: the manager's delta reaches the replica by broadcast, after its own reply.
				await expect
					.poll(async () => (await nodeParams(page, osc))?.lfo?.amplitude?.value, {
						message: 'and the replica reads what the manager holds, not what it sent'
					})
					.toBeCloseTo(0.42, 5);
			});

			await test.step('a mounted inspector resumes its parameter stream after a close', async () => {
				await selectNode(page, osc);
				// An idle node's pair is sent once per connection; a further frame says a socket reopened.
				await expect.poll(() => page.evaluate(() => (window as any).__paramFrames)).toBeGreaterThan(0);
				const before = await page.evaluate(() => {
					const w = window as any;
					for (const ws of w.__paramSockets) ws.close();
					return { sockets: w.__paramSockets.length, frames: w.__paramFrames };
				});
				await expect.poll(() => page.evaluate(() => (window as any).__paramSockets.length)).toBe(before.sockets + 1);
				await expect.poll(() => page.evaluate(() => (window as any).__paramFrames)).toBeGreaterThan(before.frames);
			});

			await test.step('a slider drag previews each move and commits on release', async () => {
				await page.getByTestId('param-search').fill('phase');
				const field = page.getByTestId('param-field-phase');
				const range = field.locator('input[type=range]');
				await range.scrollIntoViewIfNeeded();
				const box = (await range.boundingBox())!;
				const y = box.y + box.height / 2;
				const phase = async () => (await backendDoc(page)).nodes[osc].params.lfo.phase.value as number;
				await page.mouse.move(box.x + box.width * 0.2, y);
				await page.mouse.down();
				await page.mouse.move(box.x + box.width * 0.5, y, { steps: 6 });
				await expect.poll(phase, { message: 'the manager follows the finger before it lifts' }).toBeGreaterThan(0.4);
				await page.mouse.move(box.x + box.width * 0.8, y, { steps: 6 });
				await page.mouse.up();
				await expect.poll(phase).toBeGreaterThan(0.7);
				await page.getByTestId('param-search').fill('');
			});

			await test.step('a delta landing mid-drag does not put the node back where it started', async () => {
				const card = page.locator(`.svelte-flow__node[data-id="${osc}"]`);
				const header = card.locator('.header');
				const start = (await header.boundingBox())!;
				const from = { x: start.x + start.width / 2, y: start.y + start.height / 2 };
				await page.mouse.move(from.x, from.y);
				await page.mouse.down();
				await page.mouse.move(from.x + 40, from.y + 30, { steps: 4 });
				await page.mouse.move(from.x + 120, from.y + 80, { steps: 8 });
				const held = (await card.boundingBox())!;
				expect(held.x, 'the drag moved it').toBeGreaterThan(start.x + 60);
				// ANOTHER writer's edit, with the pointer still down. The document holds where the drag
				// STARTED until the drop, so a replica that re-reads it over the gesture snaps the node back.
				await rawCall(page, 'node edit', { node: buf, name: 'renamedmiddrag' });
				await expect(page.locator(`.svelte-flow__node[data-id="${buf}"]`)).toContainText('renamedmiddrag');
				const after = (await card.boundingBox())!;
				expect(Math.abs(after.x - held.x), 'the dragged node stayed under the pointer').toBeLessThan(2);
				expect(Math.abs(after.y - held.y)).toBeLessThan(2);
				await page.mouse.up();
				await expect
					.poll(async () => (await backendDoc(page)).nodes[osc].pos[0])
					.toBeGreaterThan(60);
				const rested = (await card.boundingBox())!;
				expect(Math.abs(rested.x - held.x), 'and the drop holds through the round trip').toBeLessThan(2);
			});

			await test.step('a removal leaves the two halves holding the same nothing', async () => {
				await page.evaluate(
					(us) => (window as any).goofi.commands.removeNodes(us),
					[osc, buf]
				);
				expect(await expectAgreement(page, 'after remove')).toEqual([]);
				await expect
					.poll(async () => Object.keys((await backendDoc(page)).links).length, {
						message: 'and the link went with the nodes'
					})
					.toBe(0);
			});
		} finally {
			await resetPatch(page);
		}
	});

	test('a sub-patch on the canvas and through the clipboard', async ({ page }) => {
		await openApp(page);
		try {
			await test.step('a port is a handle on the facade, a cable end there, and a node inside', async () => {
				const osc = await addReadyNode(page, 'LFO');
				const buf = await addReadyNode(page, 'Buffer', [280, 0]);
				await addLink(page, osc, 'out', buf, 'input');
				const scope = await page.evaluate(
					(us) => (window as any).goofi.commands.groupNodes(us, [0, 0]),
					[osc, buf]
				);
				// A port is born through `addNode` like anything else: its scope makes it a port.
				const port = await page.evaluate(
					(s) => (window as any).goofi.commands.addNode('InArray', [0, 40], s),
					scope
				);
				await expect(
					page.locator(`.svelte-flow__node[data-id="${scope}"] [data-handleid="${port}"]`),
					'the facade wears one handle per port, wired inside or not'
				).toHaveCount(1);

				// A cable from outside names the port, and the canvas draws it onto the facade's handle.
				const feeder = await addReadyNode(page, 'LFO', [-200, 0]);
				await addLink(page, feeder, 'out', scope, port);
				await expect(
					page.locator(`.svelte-flow__edge[data-id="${feeder}.out\u2192${port}.value"]`),
					'the canvas draws it, rerouted onto the facade'
				).toHaveCount(1);

				// Entered, the port is a full node surface with a header and a slot.
				await page.locator(`.svelte-flow__node[data-id="${scope}"]`).dblclick();
				await expect(page.getByTestId('subpatch-breadcrumb')).toBeVisible();
				const drawn = page.locator(`.svelte-flow__node[data-id="${port}"]`);
				await expect(drawn.locator('.header')).toBeVisible();
				await expect(
					drawn.locator('.svelte-flow__handle'),
					'an in port wears the one output slot its type declares'
				).toHaveCount(1);
				await page
					.getByTestId('subpatch-breadcrumb')
					.getByRole('button', { name: 'Patch', exact: true })
					.click();

				// The step after this one counts the sub-patches, and frames its own beside these two cards.
				await page.evaluate((p) => (window as any).goofi.commands.removeNodes([p]), port);
				await expect.poll(async () => (await backendDoc(page)).nodes[port]).toBeUndefined();
				await page.evaluate((s) => (window as any).goofi.commands.expandInstance(s), scope);
				await expect.poll(async () => (await backendDoc(page)).nodes[scope]).toBeUndefined();
				await page.evaluate((f) => (window as any).goofi.commands.removeNodes([f]), feeder);
				await expect.poll(() => replicaNodes(page)).toEqual([osc, buf].sort());
			});

			await test.step('a sub-patch is copied whole, and a selection is CUT into one', async () => {
				await page.context().grantPermissions(['clipboard-read', 'clipboard-write']);
				const a = await addReadyNode(page, 'LFO', [0, 300]);
				const b = await addReadyNode(page, 'Buffer', [280, 300]);
				const scope = await page.evaluate(
					(us) => (window as any).goofi.commands.groupNodes(us, [140, 300]),
					[a, b]
				);
				await expect
					.poll(async () => (await backendDoc(page)).nodes[scope]?.type)
					.toBe('SubPatch');
				const inside = async (uid: string) =>
					Object.entries((await backendDoc(page)).nodes).filter(
						([, n]: [string, any]) => n.scope === uid
					).length;
				const held = await inside(scope);

				// Copy the FACADE and paste it. A sub-patch is not one type, so what rides the
				// clipboard has to be its members, its ports and the wiring among them.
				// The steps before left the view zoomed onto other cards: frame this one first, or the
				// inspector the press opens can cover it.
				await page.locator('.svelte-flow__controls-fitview').click();
				await expect(page.locator(`.svelte-flow__node[data-id="${scope}"]`)).toBeInViewport();
				await selectNode(page, scope);
				await page.keyboard.press('Control+c');
				// Gate on the payload BEING there. A copy asks the manager for the subtree first,
				// so the clipboard is written a round trip after the key — and a paste that races
				// it reads whatever was there before.
				await expect
					.poll(() => clipboardHolds(page, scope), { message: 'the copy reached the clipboard' })
					.toBe(true);
				// The paste lands where the mouse is on the canvas, off its centre: the copy's corner is there.
				const canvas = (await page.locator('.editor-panel.canvas-wrap').boundingBox())!;
				const aim = { x: canvas.x + canvas.width / 4, y: canvas.y + canvas.height / 4 };
				await page.mouse.move(aim.x, aim.y);
				await page.keyboard.press('Control+v');
				await expect
					.poll(
						async () =>
							Object.values((await backendDoc(page)).nodes).filter(
								(n: any) => n.type === 'SubPatch'
							).length,
						{ message: 'the pasted sub-patch reached the manager' }
					)
					.toBe(2);
				const copy = Object.entries((await backendDoc(page)).nodes).find(
					([uid, n]: [string, any]) => n.type === 'SubPatch' && uid !== scope
				)![0];
				await expect.poll(() => inside(copy), { message: 'holding everything the original held' }).toBe(held);

				// CUT a plain selection, then paste it INSIDE a sub-patch. Cut is a copy and a
				// delete in one undo step; the paste lands where the editor is ENTERED, which is
				// the only way a node reaches the inside of a sub-patch by gesture.
				const c = await addReadyNode(page, 'LFO', [0, 600]);
				const d = await addReadyNode(page, 'Buffer', [280, 600]);
				await addLink(page, c, 'out', d, 'input');
				// A two-node selection is SETUP here; the gesture under test is the cut and the paste.
				await page.evaluate((us) => (window as any).goofi.commands.select(us), [c, d]);
				await page.keyboard.press('Control+x');
				await expect
					.poll(() => clipboardHolds(page, c), { message: 'the cut reached the clipboard' })
					.toBe(true);
				await expect
					.poll(async () => (await backendDoc(page)).nodes[c], {
						message: 'a cut takes the nodes out of the patch'
					})
					.toBeUndefined();
				await expect.poll(async () => (await backendDoc(page)).nodes[d], { message: 'both of them' }).toBeUndefined();

				await page.locator(`.svelte-flow__node[data-id="${scope}"]`).dblclick();
				await expect(page.getByTestId('subpatch-breadcrumb')).toBeVisible();
				await page.keyboard.press('Control+v');
				await expect
					.poll(async () => await inside(scope), {
						message: 'and the paste puts them INSIDE the sub-patch that was entered'
					})
					.toBe(held + 2);
				await page
					.getByTestId('subpatch-breadcrumb')
					.getByRole('button', { name: 'Patch', exact: true })
					.click();
			});
		} finally {
			await resetPatch(page);
		}
	});

	test('a paint pad keeps its picture through undo', async ({ page }) => {
		await openApp(page);
		try {
				await rawCall(page, 'control add', { group: 'review', kind: 'paint', element: 'picture', x: 0, y: 0, w: 5, h: 5 });
				await setPanelType(page, 'control', { state: { group: 'review' } });
				const canvas = page.getByTestId('paint-canvas');
				// A panel opens in edit mode, where a widget takes no pointer: leave it to draw.
				await page.getByTestId('control-edit-toggle').click();
				const pixels = () => canvas.evaluate((el: HTMLCanvasElement) => el.toDataURL());
				const empty = await pixels();
				const box = (await canvas.boundingBox())!;
				await page.mouse.move(box.x + box.width * 0.3, box.y + box.height * 0.3);
				await page.mouse.down();
				await page.mouse.move(box.x + box.width * 0.7, box.y + box.height * 0.7, { steps: 8 });
				await page.mouse.up();
				// The hand stroke lands in the variable's sheet, which comes back over the data plane and
				// replaces the local preview: the picture is what the manager painted.
				const inked = () =>
					page.evaluate(() => {
						const v = (window as any).goofi.query.variables().find((e: any) => e.name === 'review.picture')?.value;
						return Array.isArray(v) && v.some((row: number[][]) => row.some((px) => px[3] > 0));
					});
				await expect.poll(inked).toBe(true);
				await expect.poll(pixels).not.toBe(empty);
				const picture = await pixels();
				await undo(page);
				await expect.poll(pixels).toBe(empty);
				await redo(page);
				await expect.poll(pixels).toBe(picture);
		} finally {
			await resetPatch(page);
		}
	});

	test('two tabs on one manager converge, also in the middle of a gesture', async ({
		page,
		browser
	}: {
		page: Page;
		browser: Browser;
	}) => {
		await openApp(page);
		const second = await browser.newContext({ baseURL: page.url() });
		const other = await second.newPage();
		try {
			await openApp(other);

			await test.step('what this tab adds, the other tab sees', async () => {
				const mine = await addNode(page, 'LFO');
				await expect
					.poll(() => replicaNodes(other), { message: 'the peer mirrored the add' })
					.toContain(mine);
			});

			await test.step('each tab counts the other and sees its pointer', async () => {
				for (const tab of [page, other]) await expect(tab.getByTestId('topbar-peers')).toHaveText('2');
				await page.mouse.move(200, 300);
				await page.mouse.move(240, 320, { steps: 3 });
				await expect(other.getByTestId('peer-cursor')).toHaveCount(1);
			});

			await test.step('a peer’s delta lands mid-drag, and the marquee still selects what it drew', async () => {
				// A delta rebuilds every rendered node, and the rebuild re-derives each one's
				// `selected` flag. Re-derived from the STORE, it wiped a marquee still in the hand:
				// the box drew, the release committed nothing, and a busier patch met it more often.
				const theirs = await addNode(other, 'Buffer', [280, 0]);
				await waitForNode(page, theirs);
				await expect(page.locator('.svelte-flow__node'), 'both cards are drawn').toHaveCount(2);
				const pane = (await page.locator('.svelte-flow').boundingBox())!;
				const cards = await page.locator('.svelte-flow__node').all();
				const boxes = await Promise.all(cards.map(async (c) => (await c.boundingBox())!));
				// A card sits in the pane's own top-left corner, so the box is drawn from clear
				// ground BEYOND the cards back to that corner. Started the other way round, the
				// press lands on the top bar and drags a panel instead.
				const from = {
					x: Math.max(...boxes.map((b) => b.x + b.width)) + 24,
					y: Math.max(...boxes.map((b) => b.y + b.height)) + 24
				};
				const to = { x: pane.x + 2, y: pane.y + 2 };
				await page.keyboard.down('Shift');
				await page.mouse.move(from.x, from.y);
				await page.mouse.down();
				for (let i = 1; i <= 6; i++)
					await page.mouse.move(
						from.x + ((to.x - from.x) * i) / 6,
						from.y + ((to.y - from.y) * i) / 6
					);
				await expect(
					page.locator('.svelte-flow__selection'),
					'the drag draws a selection box'
				).toHaveCount(1);
				// The peer's edit, taken all the way to THIS tab's replica before the finger lifts.
				await renameNode(other, theirs, 'renamed');
				await expect
					.poll(async () => (await nodes(page)).map((n) => n.name), {
						message: 'the peer’s rename reached this tab mid-drag'
					})
					.toContain('renamed');
				await page.mouse.up();
				await page.keyboard.up('Shift');
				await expect
					.poll(() => selectedCount(page), { message: 'the release commits what the box drew' })
					.toBe(2);
				// No rectangle stands over the cards the box picked: a click on one of them is that
				// card's, and picks it alone.
				await page.locator('.svelte-flow__node .header').first().click();
				await expect
					.poll(() => selectedCount(page), { message: 'a click on one picked card picks it alone' })
					.toBe(1);
			});
		} finally {
			await resetPatch(page);
			await second.close();
		}
	});

	test('a tab that loses the socket rejoins on the manager’s document, not on its own', async ({
		page,
		browser
	}: {
		page: Page;
		browser: Browser;
	}) => {
		// A client that reconnects must not merge its stale replica onto a document that moved.
		// Only a real drop shows it: the backend never sees the tab go, and a fake socket never closed.
		await armSocketControl(page);
		await openApp(page);
		const peerCtx = await browser.newContext({ baseURL: page.url() });
		const peer = await peerCtx.newPage();
		try {
			await openApp(peer);

			let doomed = '';
			await test.step('the tab holds a node before it goes dark', async () => {
				doomed = await addReadyNode(page, 'LFO');
				await expectAgreement(page, 'before the drop');
			});

			await test.step('the socket drops for real, and the tab cannot reach the manager', async () => {
				await dropSocket(page);
				// OBSERVABLY down, or the mutations below race the drop and the recovery proves nothing.
				// The oracle is an RPC, because it is the only one the app has: `docSynced()` is a LATCH
				// — "this replica has pulled at least once" — and stays true through any disconnection.
				await expect
					.poll(() => reachesManager(page), { message: 'the tab lost the manager' })
					.toBe(false);
			});

			let survivor = '';
			await test.step('the document moves under it, through a tab that is still connected', async () => {
				survivor = await addNode(peer, 'Buffer', [280, 0]);
				await peer.evaluate((u) => (window as any).goofi.commands.removeNode(u), doomed);
				await expect
					.poll(() => backendNodes(peer), { message: 'the manager holds only the peer’s node' })
					.toEqual([survivor]);
			});

			await test.step('…and the tab SAYS it is dark, rather than looking healthy', async () => {
				// The half of a disconnection the user experiences. `net-frame` is the only surface that
				// reports it; the agent façade exposes no connection state at all, so nothing else in
				// this file could have noticed the socket had gone.
				await expect(
					page.getByTestId('net-frame'),
					'a tab with no manager must not look like a working one'
				).toBeVisible();
			});

			await test.step('…while the dark tab still shows what it last knew', async () => {
				// The step that makes the next one mean something: the replica is genuinely STALE here,
				// holding a node the manager no longer has and missing one it does. Without this, a tab
				// that had silently agreed all along would pass the convergence assertion below.
				expect(
					await replicaNodes(page),
					'a disconnected replica keeps its last document — it does not blank'
				).toEqual([doomed]);
			});

			await test.step('and on rejoining it takes the manager’s document whole', async () => {
				await restoreSocket(page);
				await expect
					.poll(() => reachesManager(page), { message: 'the tab reconnected' })
					.toBe(true);
				await expect
					.poll(() => replicaNodes(page), {
						message: 'the node it was holding is GONE — a merge onto a stale base would keep it'
					})
					.toEqual([survivor]);
				await expect(
					page.getByTestId('net-frame'),
					'and the alarm clears with the reconnection that ended it'
				).toHaveCount(0);
			});
		} finally {
			await restoreSocket(page).catch(() => {});
			await resetPatch(peer);
			await peerCtx.close();
		}
	});

	test('a reloaded tab keeps the undo the manager still holds for it', async ({ page }) => {
		// The actor lives in sessionStorage, so a reload rejoins as the same editor. The hello then
		// carries this actor's history, and the fresh-session reset must not drop it on the floor.
		await openApp(page);
		const undoButton = page.getByTestId('topbar-undo');
		try {
			const uid = await addReadyNode(page, 'LFO');
			await expect(undoButton, 'the reply enabled Undo').toBeEnabled();

			// The reload's socket is held back: until the document lands the page shows the loading
			// screen, never a patch that is not the manager's.
			let release = (): void => {};
			const held = new Promise<void>((landed) => (release = landed));
			await page.routeWebSocket(/\/control(\?.*)?$/, async (ws) => {
				await held;
				ws.connectToServer();
			});
			await page.reload();
			const loading = page.getByTestId('sync-screen');
			await expect(loading, 'the loading screen is up before the document').toBeVisible();
			release();
			await appReady(page);
			await expect(loading, 'and down once it landed').toHaveCount(0);
			await waitForNode(page, uid);
			await expect(undoButton, 'the hello re-enabled Undo for the same actor').toBeEnabled();

			await undo(page);
			await expect
				.poll(() => backendNodes(page), { message: 'and the undo reaches the manager' })
				.toEqual([]);
		} finally {
			await resetPatch(page);
		}
	});

	test('a client the manager cannot speak to is told, not left half-working', async ({ page }) => {
		// The frontend's `PROTOCOL_VERSION` is generated from the manager's, so only a stale bundle
		// can differ; this pins what the client does when it does. The socket is proxied to the real
		// server, and only the version of the hello frame is rewritten on the way through.
		await page.routeWebSocket(/\/control(\?.*)?$/, (ws) => {
			const server = ws.connectToServer();
			server.onMessage((m) => {
				if (typeof m !== 'string') return ws.send(m);
				try {
					const framed = JSON.parse(m);
					const payload = framed?.payload ?? framed?.result;
					if (payload && typeof payload === 'object' && 'protocol_version' in payload) {
						payload.protocol_version = 999;
						return ws.send(JSON.stringify(framed));
					}
				} catch {
					/* not a JSON frame; pass it through untouched */
				}
				ws.send(m);
			});
			ws.onMessage((m) => server.send(m));
		});
		await page.goto('/');
		await expect(
			page.getByRole('alert'),
			'a tab that cannot speak the manager’s protocol says so instead of half-working'
		).toContainText(/out of date/i);
	});
});

test('widget drags set parameter expressions with one undo step', async ({ page }) => {
	await openApp(page);
	const osc = await addReadyNode(page, 'LFO');
	await selectNode(page, osc);
	await splitRight(page);
	try {
		await addVariable(page, 'desk.level', 0.5, { kind: 'knob', min: 0, max: 1, x: 0, y: 0, w: 3, h: 3 });
		await setPanelType(page, 'control', { last: true, state: { group: 'desk' } });
		await page.getByTestId('control-edit-toggle').click();
		const widget = page.getByTestId('control-desk-level');
		const row = page.getByTestId('param-field-frequency');
		const before = (await backendDoc(page)).variables['desk.level'];
		const source = async () => (await backendDoc(page)).nodes[osc].params.lfo.frequency;
		const original = await source();
		async function dragLabel(): Promise<void> {
			await widget.hover();
			const label = (await widget.locator('.label').boundingBox())!;
			const target = (await row.boundingBox())!;
			await page.mouse.move(label.x + label.width / 2, label.y + label.height / 2);
			await page.mouse.down();
			await page.mouse.move(target.x + target.width / 2, target.y + target.height / 2, { steps: 12 });
			await expect(row).toHaveClass(/over/);
		}
		await dragLabel();
		await page.mouse.up();
		await expect.poll(async () => (await source()).expression).toBe('vars.desk.level');
		expect((await source()).mode).toBe('expression');
		expect((await backendDoc(page)).variables['desk.level']).toEqual(before);
		await undo(page);
		await expect.poll(source).toEqual(original);
		await dragLabel();
		await page.keyboard.press('Escape');
		await page.mouse.up();
		await expect(row).not.toHaveClass(/armed|over/);
		expect(await source()).toEqual(original);
	} finally {
		await resetPatch(page);
	}
});

test('a node with several outputs dropped on a param asks which, in a list the keyboard walks', async ({ page }) => {
	await openApp(page);
	const osc = await addReadyNode(page, 'LFO', [40, 40]);
	const quant = await addReadyNode(page, 'signal:Quantize', [40, 300]);
	await selectNode(page, osc);
	try {
		const row = page.getByTestId('param-field-frequency');
		await row.scrollIntoViewIfNeeded();
		const source = async () => (await backendDoc(page)).nodes[osc].params.lfo.frequency;
		const name = (await backendDoc(page)).nodes[quant].name;
		const header = page.locator(`.svelte-flow__node[data-id="${quant}"] .header`);
		const pick = page.getByTestId('quick-pick');
		// Two outputs feed a number, so the drop asks; up from the first wraps to the last.
		await dropOnRow(page, header, row);
		await expect(pick.getByRole('option')).toHaveCount(2);
		await expect(pick.getByRole('option', { name: 'out' })).toHaveAttribute('aria-selected', 'true');
		await page.keyboard.press('ArrowUp');
		await expect(pick.getByRole('option', { name: 'index' })).toHaveAttribute('aria-selected', 'true');
		await page.keyboard.press('Enter');
		await expect(pick).toHaveCount(0);
		await expect.poll(async () => (await source()).expression).toBe(`nd('${name}').out.index`);
		// The row is driven now, its controls disabled: a release over one must still end the drag.
		// Escape lets the list go, and the param keeps what it had.
		await dropOnRow(page, header, row);
		await expect(pick).toBeVisible();
		await page.keyboard.press('Escape');
		await expect(pick).toHaveCount(0);
		await expect(page.locator('.svelte-flow__node.dragging')).toHaveCount(0);
		expect((await source()).expression).toBe(`nd('${name}').out.index`);
	} finally {
		await resetPatch(page);
	}
});

test('a variables row drags its variable onto a parameter of its own form', async ({ page }) => {
	await openApp(page);
	const osc = await addReadyNode(page, 'LFO');
	await selectNode(page, osc);
	await splitRight(page);
	try {
		await addVariable(page, 'desk.level', 0.5);
		await addVariable(page, 'desk.title', 'hi');
		await setPanelType(page, 'variables', { last: true });
		const desk = page.getByTestId('variables-panel').locator('[data-group="desk"]');
		await desk.getByTestId('variable-group-toggle').click();
		const row = page.getByTestId('param-field-frequency');
		const source = async () => (await backendDoc(page)).nodes[osc].params.lfo.frequency;
		const original = await source();
		async function dragGrip(name: string): Promise<void> {
			const grip = (await desk.locator(`[data-name="${name}"]`).getByTestId('variable-grip').boundingBox())!;
			const target = (await row.boundingBox())!;
			await page.mouse.move(grip.x + grip.width / 2, grip.y + grip.height / 2);
			await page.mouse.down();
			await page.mouse.move(target.x + target.width / 2, target.y + target.height / 2, { steps: 12 });
		}
		// A text variable is no source for a number: the row never arms, and the drop writes nothing.
		await dragGrip('desk.title');
		await expect(page.getByTestId('drag-ghost')).toHaveText('vars.desk.title');
		await expect(row).not.toHaveClass(/armed|over/);
		await page.mouse.up();
		expect(await source()).toEqual(original);
		await dragGrip('desk.level');
		await expect(row).toHaveClass(/over/);
		await page.mouse.up();
		await expect.poll(async () => (await source()).expression).toBe('vars.desk.level');
		await undo(page);
		await expect.poll(source).toEqual(original);
	} finally {
		await resetPatch(page);
	}
});

test('parameter modulation menu and hover keys use expressions with undo', async ({ page }) => {
	await openApp(page);
	try {
		const osc = await addReadyNode(page, 'LFO');
		await selectNode(page, osc);
		const row = page.getByTestId('param-field-frequency');
		const source = async () => (await backendDoc(page)).nodes[osc].params.lfo.frequency;
		const original = await source();
		async function expectModulation(kind: string): Promise<void> {
			await expect.poll(async () => (await source()).expression).not.toBe(original.expression);
			const param = await source();
			expect(param.mode).toBe('expression');
			const match = param.expression.match(new RegExp(`^${kind}\\(freq=([0-9.]+)\\)$`));
			expect(match).not.toBeNull();
			const freq = Number(match![1]);
			expect(freq).toBeGreaterThanOrEqual(0.01);
			expect(freq).toBeLessThanOrEqual(0.2);
		}
		// A pick in the row menu sets the source, and one undo takes it back.
		await row.click({ button: 'right' });
		await page.getByRole('menuitem', { name: 'LFO', exact: true }).click();
		await expectModulation('lfo');
		await undo(page);
		await expect.poll(source).toEqual(original);
		// A key over the row does the same.
		await row.hover();
		await page.keyboard.press('n');
		await expectModulation('nse');
		await undo(page);
		await expect.poll(source).toEqual(original);
		await row.hover();
		await page.keyboard.press('e');
		await expect.poll(async () => (await source()).mode).toBe('expression');
		await expect.poll(async () => (await source()).expression).toBe(String(original.value));
		await page.keyboard.press('c');
		await expect.poll(async () => (await source()).mode).toBe('constant');
		// The same letters typed in a field are text, and set no source.
		const settled = await source();
		const search = page.getByTestId('param-search');
		await search.focus();
		await row.hover();
		await page.keyboard.type('lnxrce');
		await expect(search).toHaveValue('lnxrce');
		expect(await source()).toEqual(settled);
	} finally {
		await resetPatch(page);
	}
});

test('a node click clears inspector text selection before copying nodes', async ({ page }) => {
	await openApp(page);
	try {
		await page.context().grantPermissions(['clipboard-read', 'clipboard-write']);
		const uid = await addReadyNode(page, 'LFO');
		await selectNode(page, uid);
		await page.getByTestId('docs-toggle').click();
		const docs = page.getByTestId('docstring');
		const textSelection = () => page.evaluate(() => window.getSelection()!.toString());
		await docs.dblclick();
		await expect.poll(textSelection).not.toBe('');
		await page.keyboard.press('Control+c');
		await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toBe(await textSelection());
		await selectNode(page, uid);
		await expect.poll(textSelection).toBe('');
		await page.keyboard.press('Control+c');
		await expect.poll(() => clipboardHolds(page, uid)).toBe(true);
		await page.keyboard.press('Control+v');
		await expect.poll(async () => Object.keys((await backendDoc(page)).nodes).length).toBe(2);
	} finally {
		await resetPatch(page);
	}
});
