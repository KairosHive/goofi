// One patch, built with a finger: no interaction lives behind hover, right-click or a keyboard
// chord alone. It is a session, because a gesture means something only in sequence. Tap-target
// and font sizes under a finger are invariants swept by `integrity.spec.ts`, not asserted here.

import { test, expect, type Locator, type Page } from '@playwright/test';
import { setPanelType, openApp, resetPatch } from '../lib/app';
import { addReadyNode, addVariable, frameSummary, nodeParams, nodes, selectedCount, tapNode, updateParam } from '../lib/goofi';
import { rawCall } from '../lib/raw';
import { emptySpot, pinch, swipe, touchSession } from '../lib/touch';

/** The inspector pane. */
const pane = (page: Page): Locator => page.getByTestId('auto-side-panel').first();

/** A long press at `p`, the coarse door onto everything hover and right-click own on a desktop:
 * the finger stays down until `opened` shows. */
async function longPress(page: Page, p: { x: number; y: number }, opened: Locator): Promise<void> {
	const touch = await touchSession(page);
	await touch.down(p);
	await expect(opened, 'the held finger opened its menu').toBeVisible();
	await touch.up();
}

/** Wait until every finite animation ended: a raw touch does not wait for a sliding sheet. */
const settled = (page: Page): Promise<unknown> =>
	page.evaluate(() =>
		Promise.all(
			document
				.getAnimations()
				.filter((a) => a.effect?.getTiming().iterations !== Infinity)
				.map((a) => a.finished.catch(() => undefined))
		)
	);

test('a pinch far out keeps a viewer\'s stream, however small the card draws', async ({ page }) => {
	// A pinch must not let the stream go for zoom alone: `/data` keeps arriving for the slot past
	// a 0.3 zoom. The fingers close about the card, so it never leaves the viewport.
	await openApp(page);
	try {
		const osc = await addReadyNode(page, 'LFO', [40, 200]);
		await updateParam(page, osc, 'lfo', 'mode', 'block');
		await updateParam(page, osc, 'lfo', 'sfreq', 64);
		const card = page.locator(`.svelte-flow__node[data-id="${osc}"]`);
		await expect(card.locator('.slot-viewer .body')).toBeVisible();
		await expect.poll(() => frameSummary(page, osc)).not.toBeNull();
		const rate = () =>
			page.evaluate((u) => (window as any).goofi.query.arrivalRate(u, 'out') ?? 0, osc);
		await expect.poll(rate, 'the viewer draws the stream').toBeGreaterThan(0);

		// The pane's own scale, read off its transform: the number the demand is sized from.
		const zoom = () =>
			page.locator('.svelte-flow__viewport').evaluate(
				(el) => Number(/scale\(([\d.]+)\)/.exec(el.style.transform)?.[1] ?? 1)
			);
		const pinchTo = async (reached: (z: number) => boolean, factor: number) => {
			await expect
				.poll(async () => {
					if (reached(await zoom())) return true;
					const c = (await card.boundingBox())!;
					const centre = { x: Math.round(c.x + c.width / 2), y: Math.round(c.y + c.height / 2) };
					// Fingers clear of the card on either side, or the pinch drags the card instead.
					const gap = Math.round(c.height + 2 * 60);
					await pinch(page, centre, gap, gap * factor);
					return reached(await zoom());
				})
				.toBe(true);
		};
		await pinchTo((z) => z < 0.28, 0.5);
		await expect.poll(rate, 'far out, the stream still arrives for the slot').toBeGreaterThan(0);
		await expect.poll(() => frameSummary(page, osc)).not.toBeNull();
	} finally {
		await resetPatch(page);
	}
});

test('a patch authored with a finger, and every door hover owns on a desktop', async ({ page }) => {
	await openApp(page);
	try {
		await test.step('a long press on bare canvas opens the add-node menu, where the finger was', async () => {
			// The coarse door onto right-click. Without it the canvas has no way in at all on a phone.
			const spot = await emptySpot(page);
			const menu = page.getByTestId('add-node-menu-anchor');
			const touch = await touchSession(page);
			await touch.down(spot);
			await expect(menu, 'the press opens it while the finger is still down').toBeVisible();
			// The touchend ENDING the opening gesture must not read as a dismissal: it lands on the
			// click-catcher the press itself mounted mid-gesture.
			await touch.up();
			await expect(menu, 'and the release does not close what the press opened').toBeVisible();
			await page.keyboard.press('Escape');
			await expect(menu).toHaveCount(0);
		});

		let osc = '';
		let lfo = '';
		let lfoName = '';
		await test.step('a tap selects a node, and the inspector arrives as a sheet', async () => {
			osc = await addReadyNode(page, 'LFO', [40, 40]);
			await tapNode(page, osc);
			await expect.poll(() => selectedCount(page)).toBe(1);
			await expect(pane(page), 'a single selection opens the inspector').toHaveClass(/open/);
		});

		await test.step('a node carried onto a param row is read by it', async () => {
			lfo = await addReadyNode(page, 'LFO', [40, 260]);
			lfoName = (await nodes(page)).find((n) => n.uid === lfo)!.name;
			await tapNode(page, osc);
			await expect(pane(page)).toHaveClass(/open/);
			const row = pane(page).getByTestId('param-field-amplitude');
			// The row can be below the fold of a phone's sheet.
			await row.scrollIntoViewIfNeeded();
			const card = (await page.locator(`.svelte-flow__node[data-id="${lfo}"] .header`).boundingBox())!;
			const at = (await row.boundingBox())!;
			const to = { x: Math.round(at.x + at.width / 2), y: Math.round(at.y + at.height / 2) };
			await swipe(page, { x: Math.round(card.x + card.width / 2), y: Math.round(card.y + card.height / 2) }, to);
			await expect.poll(async () => (await nodeParams(page, osc))?.lfo.amplitude.expression).toBe(`nd('${lfoName}')`);
		});

		await test.step('a long press on a control tells what it does, and does NOT do it', async () => {
			// A finger can ask a control's name without pressing it. The control is named by test id:
			// which one is first in the header depends on the panel's width.
			const tip = page.getByTestId('title-tip');
			const btn = page.getByTestId('panel-maximize').first();
			const b = (await btn.boundingBox())!;
			const touch = await touchSession(page);
			await touch.down({ x: Math.round(b.x + b.width / 2), y: Math.round(b.y + b.height / 2) });
			await expect(tip, 'the press surfaces the title the finger is on').toHaveText('Maximize');
			await touch.up();
			// `toggleMaximize` would have flipped this to "Restore" had the press gone through as a
			// click. Asking what a control does must never be the same as using it.
			await expect(tip, 'and releasing leaves the answer standing').toHaveText('Maximize');
		});

		await test.step('a drag on the canvas PANS, and opens nothing', async () => {
			// LAST, because it moves the viewport: every step above has to be able to reach the node it
			// put there. A pan must not read as the press that opens the menu, or the canvas becomes
			// unusable the moment anyone scrolls it.
			const from = await emptySpot(page);
			const view = () => page.locator('.svelte-flow__viewport').first().evaluate((el: HTMLElement) => el.style.transform);
			const before = await view();
			await swipe(page, from, { x: from.x - 90, y: from.y - 60 });
			await expect.poll(view, 'the drag moved the viewport').not.toBe(before);
			await expect(
				page.getByTestId('add-node-menu-anchor'),
				'a pan is not a press'
			).toHaveCount(0);
		});

		await test.step('a control widget turns under a finger, and MOVES once the panel is in edit mode', async () => {
			// LAST: it turns the editor panel into a control panel, so every canvas step above
			// still has its canvas.
			await addVariable(page, 'desk.level', 0.5, { kind: 'knob', min: 0, max: 1, step: 0.01, x: 0, y: 0, w: 3, h: 3 });
			await setPanelType(page, 'control', { state: { group: 'desk' } });
			await expect(page.getByTestId('control-panel')).toHaveAttribute('data-edit', 'true');
			await page.getByTestId('control-edit-toggle').tap();
			const knob = page.getByTestId('control-desk-level');
			await expect(knob).toBeVisible();
			const level = () =>
				page.evaluate(
					() => (window as any).goofi.query.variables().find((g: { name: string }) => g.name === 'desk.level').value
				);

			// The claim is the GESTURE, so the finger does it: a drag up turns the knob.
			const box = (await knob.boundingBox())!;
			const centre = { x: Math.round(box.x + box.width / 2), y: Math.round(box.y + box.height / 2) };
			await swipe(page, centre, { x: centre.x, y: centre.y - 60 });
			await expect.poll(level, 'a drag on a widget turns it').toBeGreaterThan(0.5);

			// …and the same drag MOVES it once edit mode is on, which is the whole mode switch.
			await page.getByTestId('control-edit-toggle').tap();
			// The palette opening under the board is the sign the mode landed.
			await expect(page.getByTestId('control-palette'), 'edit mode opened the palette').toBeVisible();
			const before = (await knob.boundingBox())!;
			await expect.poll(level).not.toBeNull();
			const held = await level();
			const grip = { x: Math.round(before.x + 6), y: Math.round(before.y + 6) };
			await swipe(page, grip, { x: grip.x + Math.round(before.width), y: grip.y });
			await expect
				.poll(async () => (await knob.boundingBox())!.x, 'the widget moved')
				.toBeGreaterThan(before.x);
			await expect.poll(level, 'and moving it did not turn it').toBe(held);

			// Edit mode also opens the palette, and a chip dragged onto the board bears a widget where
			// it lands, named for its kind — the one door a new element has.
			// …let go BELOW the board's own box, in the empty scroll area: the board is only as tall as
			// its widgets, and a drop on the space under them is the drop a finger makes.
			const chip = page.getByTestId('control-palette-slider');
			const cb = (await chip.boundingBox())!;
			const bb = (await page.getByTestId('control-board').boundingBox())!;
			await swipe(
				page,
				{ x: Math.round(cb.x + cb.width / 2), y: Math.round(cb.y + cb.height / 2) },
				{ x: Math.round(bb.x + bb.width * 0.3), y: Math.round(bb.y + bb.height + 40) }
			);
			await expect(
				page.getByTestId('control-desk-slider0'),
				'the drop bore a slider with a fresh name'
			).toBeVisible();
		});
	} finally {
		await resetPatch(page);
	}
});
test('a finger held on a viewer reads it, and follows as it moves, without moving the card', async ({ page }) => {
	// There is no hover on a touch screen, so the finger IS the hover: the readout shows while it
	// is down and follows it. The finger is reading the picture, not carrying the node. An image
	// answers under every cell, so the readout's presence is the finger's alone.
	await openApp(page);
	try {
		const c = await addReadyNode(page, 'signal:Constant', [40, 200]);
		await updateParam(page, c, 'constant', 'shape', '4,4');
		await rawCall(page, 'node edit', { node: c, viewer: [{ slot: 'out', kind: 'image' }] });
		const card = page.locator(`.svelte-flow__node[data-id="${c}"]`);
		const body = card.locator('.slot-viewer .body');
		await expect(body).toBeVisible();
		await expect.poll(() => frameSummary(page, c)).not.toBeNull();
		const before = (await card.boundingBox())!;
		const box = (await body.boundingBox())!;
		const readout = page.locator('.viewer-hover-readout');
		const touch = await touchSession(page);
		const at = { x: Math.round(box.x + box.width / 2), y: Math.round(box.y + box.height / 2) };
		await touch.down(at);
		await expect(readout, 'the press reads the cell under the finger').toHaveCount(1);
		await touch.moveTo({ x: at.x + 30, y: at.y + 10 });
		await expect(readout, 'and holds through the move').toHaveCount(1);
		await touch.up();
		await expect(readout, 'and goes with the finger').toHaveCount(0);
		const after = (await card.boundingBox())!;
		expect([after.x, after.y], 'the card stayed where it was').toEqual([before.x, before.y]);
	} finally {
		await resetPatch(page);
	}
});

test('a held slot is picked for reference, and a held param takes it without toggling its row', async ({ page }) => {
	await openApp(page);
	const param = async (u: string, name: string, key: 'mode' | 'expression'): Promise<unknown> =>
		(await nodeParams(page, u))?.lfo[name][key];
	const centre = async (l: Locator) => {
		const b = (await l.boundingBox())!;
		return { x: Math.round(b.x + b.width / 2), y: Math.round(b.y + b.height / 2) };
	};
	const corner = async (l: Locator) => {
		const b = (await l.boundingBox())!;
		return { x: Math.round(b.x + 2), y: Math.round(b.y + 2) };
	};
	try {
		const osc = await addReadyNode(page, 'LFO', [40, 40]);
		const lfo = await addReadyNode(page, 'LFO', [40, 260]);

		await test.step('a double tap on the inspector\'s name field renames the node', async () => {
			await tapNode(page, lfo);
			const name = pane(page).getByTestId('node-name');
			// A trial waits for the sheet to come to rest under the name.
			await name.tap({ trial: true });
			const at = await centre(name);
			const touch = await touchSession(page);
			for (let i = 0; i < 2; i++) {
				await touch.down(at);
				await touch.up();
			}
			const input = pane(page).getByTestId('node-name-input');
			await expect(input, 'the taps opened the field and kept it').toBeFocused();
			await input.fill('carrier');
			await input.press('Enter');
			await expect.poll(async () => (await nodes(page)).find((n) => n.uid === lfo)?.name).toBe('carrier');
		});

		await test.step('a held output slot is picked, and a held param reads it', async () => {
			const pin = page.locator(`.svelte-flow__node[data-id="${lfo}"] [data-testid="slot-output-pin"]`);
			const pick = page.getByRole('menuitem', { name: 'Select for reference' });
			// The sheet covers the canvas; its ✕ clears the way to the slot.
			await pane(page).getByTestId('inspector-close').tap();
			await expect(pane(page)).not.toHaveClass(/open/);
			await settled(page);
			await longPress(page, await centre(pin), pick);
			await pick.tap();
			await tapNode(page, osc);
			const field = pane(page).getByTestId('param-field-frequency');
			await settled(page);
			await field.scrollIntoViewIfNeeded();
			const take = page.getByRole('menuitem', { name: "Reference selection: nd('carrier')" });
			await longPress(page, await corner(field), take);
			await expect(field.getByRole('button', { name: 'frequency', exact: true }), 'the hold does not toggle the row').toHaveAttribute('aria-expanded', 'false');
			await take.tap();
			await expect.poll(() => param(osc, 'frequency', 'mode')).toBe('expression');
			await expect.poll(() => param(osc, 'frequency', 'expression')).toBe("nd('carrier')");
			await expect(page.getByTestId('reference-edge'), 'the selected node draws what it reads').toHaveCount(1);
		});
	} finally {
		await resetPatch(page);
	}
});
