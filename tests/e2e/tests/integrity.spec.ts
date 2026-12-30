// One complex scene, built up in stages, swept for structural violations after each. It asserts no
// design value: every rule in `lib/invariants` compares the app against itself or its `--hit`
// token. It runs in every viewport project, which makes it the responsive test.

import { test, expect, type Page } from '@playwright/test';
import { closeAddedTab, closeSplit, splitRight, openApp, resetPatch } from '../lib/app';
import { expectIntact } from '../lib/invariants';
import { addLink, addReadyNode, frameSummary, selectNode, updateParam } from '../lib/goofi';
import { rawCall } from '../lib/raw';

/** Open the panel header menu, reveal its content submenu, and answer every row it shows. */
async function panelTypeRows(page: Page): Promise<string[]> {
	await page.getByTestId('panel-header').first().click({ button: 'right' });
	await page.locator('.context-menu .item', { hasText: 'Change content' }).first().hover();
	await expect(page.locator('.context-menu .item').nth(6)).toBeVisible();
	const rows = (await page.locator('.context-menu .item').allTextContents()).map((t) => t.trim());
	await page.keyboard.press('Escape');
	return rows;
}

/** Switch the first panel to the type named in its own switcher. */
async function choosePanelType(page: Page, name: string): Promise<void> {
	await page.getByTestId('panel-header').first().click({ button: 'right' });
	await page.locator('.context-menu .item', { hasText: 'Change content' }).first().hover();
	await page.locator('.context-menu .item', { hasText: new RegExp(`^\\s*${name}\\s*$`) })
		.first()
		.click();
	await expect(page.locator('.context-menu')).toHaveCount(0);
}

test('a patch under construction holds together at every stage', async ({ page }) => {
	const thrown: string[] = [];
	page.on('pageerror', (e) => thrown.push(String(e)));
	await openApp(page);
	const wide = (page.viewportSize()?.width ?? 0) >= 900;
	try {
		await test.step('an empty workspace', async () => {
			await expectIntact(page, 'the empty app');
		});

		await test.step('the node menu', async () => {
			await page.locator('.svelte-flow__pane').first().dblclick();
			const menu = page.getByRole('dialog', { name: 'Add node', exact: true });
			await expect(menu).toBeVisible();
			await expectIntact(page, 'the node menu');
			await page.getByTestId('add-menu-search').press('Escape');
			await expect(menu).toHaveCount(0);
		});

		let osc = '';
		let buf = '';
		await test.step('two nodes on the canvas, wired', async () => {
			osc = await addReadyNode(page, 'LFO', [40, 40]);
			buf = await addReadyNode(page, 'Buffer', [320, 40]);
			await addLink(page, osc, 'out', buf, 'input');
		});

		await test.step('a viewer streaming real frames', async () => {
			await expect.poll(() => frameSummary(page, buf), { message: 'frames reached the tab' }).not.toBeNull();
			await expectIntact(page, 'a streaming viewer');
		});

		await test.step('a node that fails run after run wears a warning sign on its top right corner', async () => {
			const bad = await addReadyNode(page, 'Reshape', [320, 220]);
			await updateParam(page, bad, 'reshape', 'shape', '0');
			await addLink(page, osc, 'out', bad, 'input');
			const card = page.locator(`.svelte-flow__node[data-id="${bad}"] .goofi-node`);
			const sign = card.getByTestId('node-limited');
			await expect(sign).toBeVisible();
			// ON the corner: the sign's box holds the card's top right point.
			const [box, at] = [(await card.boundingBox())!, (await sign.boundingBox())!];
			const corner = { x: box.x + box.width, y: box.y };
			expect(at.x <= corner.x && corner.x <= at.x + at.width && at.y <= corner.y && corner.y <= at.y + at.height, 'the sign holds the corner').toBe(true);
			await expectIntact(page, 'a limited node');
			// The run that succeeds takes the sign away.
			await updateParam(page, bad, 'reshape', 'shape', '');
			await expect(sign).toHaveCount(0);
		});

		await test.step('the inspector open over it, with every param group rendered', async () => {
			await selectNode(page, osc);
			await expect(page.getByTestId('auto-side-panel')).toHaveClass(/open/);
			await expectIntact(page, 'the inspector open');
		});

		await test.step('a long name does not burst the boxes that carry it', async () => {
			// The scene's one adversarial input. Everything else here is well-behaved content, and a
			// layout only falls apart when something in it is bigger than the design imagined. Renamed
			// through the inspector's own header, because there is no rename on the command façade.
			const panel = page.getByTestId('auto-side-panel');
			await panel.getByTestId('node-name').click();
			const input = panel.getByTestId('node-name-input');
			await input.fill('anodenamefarlongerthananyheaderwasdrawntohold');
			await input.press('Enter');
			await expect
				.poll(() => page.evaluate((u) => (window as any).goofi.query.node(u)?.name, osc))
				.toContain('farlonger');
			await expectIntact(page, 'a very long node name');
		});

		if (wide) {
			await test.step('a second panel beside the first', async () => {
				// The inspector is parked first: it is an overlay ON the editor, and a split under an
				// open one puts the new panel's header beneath it.
				await page.getByTestId('auto-side-panel').getByTestId('inspector-close').click();
				await expect(page.getByTestId('auto-side-panel')).not.toHaveClass(/open/);
				await splitRight(page);
				await expectIntact(page, 'a split workspace');
				// The new panel offers its types as tiles: every one whole, in whatever box the panel has.
				const launcher = page.getByTestId('empty-panel');
				const count = await launcher.getByRole('button').count();
				expect(count, 'the launcher offers the panel types').toBeGreaterThan(1);
				const size = page.viewportSize()!;
				const shape = (): Promise<{ whole: number; holes: number }> => launcher.evaluate((el) => {
					const o = el.getBoundingClientRect();
					const whole = (r: DOMRect): boolean => r.width > 0 && r.left >= o.left - 1 && r.right <= o.right + 1 && r.top >= o.top - 1 && r.bottom <= o.bottom + 1;
					const tiles = Array.from(el.querySelectorAll('button')).map((b) => b.getBoundingClientRect());
					const cells = new Set(tiles.map((r) => Math.round(r.top))).size * new Set(tiles.map((r) => Math.round(r.left))).size;
					return { whole: tiles.filter(whole).length, holes: cells - tiles.length };
				});
				// A window with room for two columns: the rows are even, one tile short at most for an odd count.
				await page.setViewportSize({ width: 1280, height: 720 });
				await expect.poll(async () => (await shape()).holes, { message: 'the tiles stand in even rows' }).toBeLessThanOrEqual(count % 2);
				for (const box of [{ width: size.width, height: 240 }, { width: 520, height: size.height }, { width: 420, height: 230 }]) {
					await page.setViewportSize(box);
					await expect
						.poll(async () => (await shape()).whole, { message: `every tile is whole in a ${box.width}x${box.height} window` })
						.toBe(count);
				}
				await page.setViewportSize(size);
				await closeSplit(page);
			});
		}

		await test.step('two slots armed for recording', async () => {
			// The recorder panel is swept with CONTENT: a row per armed stream, which is the part of
			// it a restyle can crush. The rows ride the document, so the walk below meets them.
			await page.evaluate(
				([a, b]) => {
					const g = (window as any).goofi;
					return Promise.all([g.commands.armSlot(a, 'out'), g.commands.armSlot(b, 'out')]);
				},
				[osc, buf]
			);
			await expect
				.poll(() => page.evaluate(() => (window as any).goofi.query.armed().length))
				.toBe(2);
		});

		await test.step('a second workspace tab', async () => {
			await page.evaluate(() => (window as any).goofi.commands.addTab());
			await expect(page.getByTestId('workspace-tabs').locator('.ui-tab')).toHaveCount(2);
			await expectIntact(page, 'a second tab');
			await closeAddedTab(page);
		});

		if (wide) {
			await test.step('every panel type the build offers, one after another', async () => {
				// The sweep names no element, so a panel type added later is covered the day it renders —
				// but only if the scene MOUNTS it. The list comes from the panel's own switcher rather
				// than from a literal here, so a new type joins this walk by existing.
				const CHROME = ['split', 'maximize', 'change content', 'close'];
				const names = (await panelTypeRows(page)).filter(
					(n) => !CHROME.some((c) => n.toLowerCase().includes(c))
				);
				// A machine with every kind of thing on it, so the State machine panel mounts a full scene.
				await rawCall(page, 'machine add', { name: 'sweep' });
				await rawCall(page, 'machine attribute add', { machine: 'sweep', name: 'level', value: 0.5, kind: { type: 'num', vmin: 0, vmax: 1 } });
				await rawCall(page, 'machine state add', { machine: 'sweep', name: 'A', pos: [0, 0], values: { level: 0.2 } });
				await rawCall(page, 'machine state add', { machine: 'sweep', name: 'B', pos: [320, 40] });
				await rawCall(page, 'machine transition add', { machine: 'sweep', from: 'A', to: 'B', duration: 1 });
				await rawCall(page, 'machine transition add', { machine: 'sweep', from: 'B', to: 'B', condition: 'vars.system.time > 1' });
				await rawCall(page, 'machine state edit', { machine: 'sweep', name: 'A', interval: 2, noop: 0.5, weights: { t1: 0.5 } });
				await rawCall(page, 'machine playhead add', { machine: 'sweep', start: 'A' });
				for (const name of names) {
					await choosePanelType(page, name);
					if (name === 'State machine') {
						// A panel holds its machine by id.
						const sweep = Object.entries((await rawCall(page, 'machine list')).result.machines).find(([, m]: any) => m.name === 'sweep')![0];
						await page.evaluate((machine) => {
							const g = (window as any).goofi;
							g.commands.setPanelState(g.query.panels()[0].panelId, { machine });
						}, sweep);
						await expect(page.getByTestId('state-card-A')).toBeVisible();
					}
					if (name === 'Inspector') {
						await page.getByTestId('panel-node').locator('select').selectOption(osc);
						await expect(page.locator('.param-form')).toBeVisible();
					}
					if (name === 'Recorder')
						await expect(page.getByTestId('recorder-stream').first()).toBeVisible();
					await expectIntact(page, `the ${name} panel`);
				}
				await choosePanelType(page, 'Node Editor');
				await rawCall(page, 'machine remove', { machine: 'sweep' });
			});
		}

		await test.step('and the renderer threw nothing along the way', async () => {
			expect(thrown).toEqual([]);
		});
	} finally {
		await resetPatch(page);
	}
});

test('the primitive gallery holds together', async ({ page }) => {
	// `/dev/ui` renders one sample of every primitive the `#lib/ui` barrel exports. It is served
	// only under `--debug`, which is how the fleet spawns.
	await page.goto('/dev/ui');
	await expect(page.getByTestId('ui-button-default-md')).toBeVisible();
	await expectIntact(page, 'the primitive gallery');
});
