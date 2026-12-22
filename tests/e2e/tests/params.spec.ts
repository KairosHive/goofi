// The inspector's param widgets that have a gesture of their own: a list section, the colormap
// editor, the colour picker and the refreshable list. Each runs with a mouse and with a finger.

import { test, expect, type Page } from '@playwright/test';
import { openApp, resetPatch } from '../lib/app';
import { addReadyNode, nodeParams, selectNode } from '../lib/goofi';
import { rawCall, writeNode } from '../lib/raw';
import { touchSession, type TouchSession } from '../lib/touch';

/** Use the project's pointer for held drags. */
async function pointerSession(page: Page, hasTouch: boolean): Promise<TouchSession> {
	if (hasTouch) return touchSession(page);
	return {
		down: async ({ x, y }) => {
			await page.mouse.move(x, y);
			await page.mouse.down();
		},
		moveTo: ({ x, y }) => page.mouse.move(x, y, { steps: 6 }),
		up: () => page.mouse.up()
	};
}

test('a list section opens one slot per count, and its + button opens another', async ({ page, hasTouch }) => {
	await openApp(page);
	try {
		// Gradient's stops are a list: a count row heads it, and each open slot shows its members.
		const uid = await addReadyNode(page, 'graphics:Gradient', [300, 60]);
		await selectNode(page, uid);
		const row = (key: string) => page.locator(`[data-param-key="${key}"]`);
		const slot = (n: number) => page.getByTestId(`param-slot-stops-${n}`);
		const count = page.getByTestId('param-count-stops');
		await expect(count).toHaveText('2');

		await page.getByTestId('param-count-more-stops').click();
		await expect(count).toHaveText('3');
		await expect(row('ramp/at_2')).toBeVisible();
		await expect(slot(2).getByTestId('param-slot-number')).toHaveText('3');

		// A slot drags by its grip into another place, and the values follow: the third goes first.
		for (const [name, value] of [['at_1', 0.7], ['at_2', 0.9]] as const) {
			await rawCall(page, 'node param edit', { node: uid, param: `ramp/${name}`, value });
		}
		const state = async () => JSON.stringify((await rawCall(page, 'node state', { node: uid })).result);
		await expect.poll(state).toContain('ramp.at_2 = 0.9');
		const grip = slot(2).getByTestId('param-slot-grip');
		await grip.scrollIntoViewIfNeeded();
		const from = (await grip.boundingBox())!;
		const hand = await pointerSession(page, hasTouch);
		await hand.down({ x: from.x + from.width / 2, y: from.y + from.height / 2 });
		await expect(slot(2), 'the grip lifts the third slot').toHaveClass(/lifted/);
		// A short inspector cannot show both ends of this list at once.
		await slot(0).getByTestId('param-slot-grip').scrollIntoViewIfNeeded();
		const target = (await slot(0).boundingBox())!;
		await hand.moveTo({ x: target.x + 20, y: target.y + 2 });
		await expect(slot(0), 'the drop line shows above the first slot').toHaveClass(/before/);
		await hand.up();
		await expect.poll(state).toMatch(/ramp\.at_0 = 0\.9[\s\S]*ramp\.at_1 = 0 [\s\S]*ramp\.at_2 = 0\.7/);

		// A slot's X closes THAT slot: the ones after it move up, and the list is one shorter.
		await slot(1).getByTestId('param-slot-remove').click();
		await expect(count).toHaveText('2');
		await expect(row('ramp/at_2')).toHaveCount(0);
		await expect.poll(state).toMatch(/ramp\.at_0 = 0\.9[\s\S]*ramp\.at_1 = 0\.7/);
	} finally {
		await resetPatch(page);
	}
});

test('a colormap list shows under custom alone, and its configurator seeds, adds, drags and removes stops', async ({ page, hasTouch }) => {
	await openApp(page);
	try {
		// The `show` rule on the page: SignalIn's stops are hidden under a preset colormap, and
		// under `custom` they are one row, the map.
		const uid = await addReadyNode(page, 'graphics:SignalIn', [300, 60]);
		await selectNode(page, uid);
		const row = (key: string) => page.locator(`[data-param-key="${key}"]`);
		await expect(row('signal/colormap')).toBeVisible();
		await expect(row('signal/stops')).toHaveCount(0);
		await rawCall(page, 'node param edit', { node: uid, param: 'signal/colormap', value: 'custom' });
		const bar = page.getByTestId('param-colormap');
		await expect(bar).toHaveAttribute('title', '2 stops');
		await bar.click();
		const pop = page.getByTestId('colormap-pop');
		await expect(pop).toBeVisible();
		const state = async () => JSON.stringify((await rawCall(page, 'node state', { node: uid })).result);

		// A preset seeds the whole list: jet is six stops, evenly spaced and blended straight.
		await pop.getByTestId('colormap-preset-jet').click();
		await expect(bar).toHaveAttribute('title', '6 stops');
		await expect.poll(state).toMatch(/signal\.at_1 = 0\.2 [\s\S]*signal\.colour_5 = \[0\.50\d*, 0, 0, 1\]/);

		// A press on the track where no handle is opens a stop there, in its place by `at`.
		const track = pop.getByTestId('colormap-bar');
		const box = (await track.boundingBox())!;
		await track.click({ position: { x: box.width * 0.5, y: box.height / 2 } });
		await expect(bar).toHaveAttribute('title', '7 stops');
		await expect.poll(state).toMatch(/signal\.at_3 = 0\.(49|5)\d* /);

		// A handle drags along the track, and the list re-orders by place: the stop from the middle
		// lands at 0.9, past the one at 0.8, so it is the sixth of seven.
		const handle = pop.getByTestId('colormap-stop-3');
		const from = (await handle.boundingBox())!;
		const hand = await pointerSession(page, hasTouch);
		await hand.down({ x: from.x + from.width / 2, y: from.y + from.height / 2 });
		await hand.moveTo({ x: box.x + box.width * 0.9, y: box.y + box.height / 2 });
		await hand.up();
		await expect.poll(state).toMatch(/signal\.at_5 = 0\.(89|9)\d* /);

		// A stop's ✕ closes it.
		await pop.getByTestId('colormap-remove-6').click();
		await expect(bar).toHaveAttribute('title', '6 stops');
		await expect.poll(state).toMatch(/signal\.stops = 6 /);
	} finally {
		await resetPatch(page);
	}
});

test('a colour param is picked, and its alpha slid', async ({ page, hasTouch }) => {
	await openApp(page);
	try {
		const uid = await addReadyNode(page, 'graphics:Threshold', [300, 60]);
		await selectNode(page, uid);
		const above = page.locator('[data-param-key="threshold/above"]');
		const picker = above.getByTestId('param-color');
		await picker.getByRole('button').click();
		const state = async () => JSON.stringify((await rawCall(page, 'node state', { node: uid })).result);
		// Hue 0 and the square's top-right corner is pure red; the alpha strip is in the same picker.
		await page.getByTestId('color-hue').fill('0');
		const square = page.getByTestId('color-square');
		const box = (await square.boundingBox())!;
		await square.click({ position: { x: box.width - 1, y: 1 } });
		// A hand lands within a pixel of the corner, so the colour is red to the nearest hundredth.
		const red = (alpha: string) => new RegExp(`threshold\\.above = \\[(1|0\\.99\\d*), 0(\\.00\\d*)?, 0(\\.00\\d*)?, ${alpha}\\] \\(4d color 0\\.\\.1\\)`);
		await expect.poll(state).toMatch(red('1'));
		await page.getByTestId('color-alpha').fill('0.5');
		await expect.poll(state).toMatch(red('0\\.5'));
		// The hex field names the colour exactly, alpha byte included.
		await page.getByTestId('color-hex').fill('#ff000080');
		await page.getByTestId('color-hex').press('Enter');
		await expect.poll(state).toContain('threshold.above = [1, 0, 0, 0.5019608]');

		// The picker closes first: a press beside it would close it and do nothing else.
		await page.keyboard.press('Escape');
		await expect(page.getByTestId('color-hex')).toHaveCount(0);
		// Opened as a vector, a colour shows one row per element, and each takes its own source.
		await above.getByRole('button', { name: 'above', exact: true }).click();
		await expect(above.getByTestId('param-list')).toHaveValue(/^\[1, 0, 0, 0\.5/);
		await above.getByTestId('param-view-individual').click();
		await expect(above.getByTestId('param-elements').locator('.pf-element')).toHaveCount(4);
		await expect(above.getByTestId('param-list')).toHaveCount(0);
		await above.getByTestId('param-element-mode-expression-1').click();
		const text = async () => (await rawCall(page, 'node state', { node: uid })).result.text as string;
		await expect.poll(text).toMatch(/threshold\.above\[1\] = expr: 0/);
		await above.getByTestId('param-element-number-2').fill('0.25');
		await above.getByTestId('param-element-number-2').press('Enter');
		await expect.poll(text).toMatch(/threshold\.above = \[1, 0, 0\.25, 0\.5019608\]/);
		await above.getByTestId('param-element-mode-constant-1').click();
		await expect.poll(text).not.toMatch(/above\[1\] = expr:/);

		// Back in colour view the picker drives the same list: a drag on the alpha strip holds.
		await above.getByTestId('param-view-list').click();
		await picker.getByRole('button').click();
		const strip = page.getByTestId('color-alpha');
		await strip.scrollIntoViewIfNeeded();
		const sbox = (await strip.boundingBox())!;
		const hand = await pointerSession(page, hasTouch);
		await hand.down({ x: sbox.x + sbox.width * 0.4, y: sbox.y + sbox.height / 2 });
		await hand.moveTo({ x: sbox.x + sbox.width * 0.9, y: sbox.y + sbox.height / 2 });
		await hand.up();
		await expect.poll(text).toMatch(/threshold\.above = \[1, 0, 0\.25, 0\.[89]\d*\]/);
	} finally {
		await resetPatch(page);
	}
});

test('a refreshable list scans as it opens and on request, and takes a pick', async ({ page }) => {
	await openApp(page);
	try {
		// Each scan finds one more entry than the last, so a list names the scan it shows.
		await writeNode(page, 'found_list.py', `import goofi
class FoundList(goofi.SignalNode):
    OUTPUTS = {"out": goofi.DataType.ARRAY}
    PARAMS = {"io": {"device": goofi.StringParam("", options=[""], refresh=True)}}
    def setup(self):
        self.scans = 0
    def process(self):
        return None
    def refresh_io_device(self):
        self.scans += 1
        return [f"found {k}" for k in range(1, self.scans + 1)]
`);
		const uid = await addReadyNode(page, 'FoundList', [300, 60]);
		await selectNode(page, uid);
		const face = page.locator('[data-param-key="io/device"]').getByTestId('param-refresh');
		const list = page.getByRole('listbox');
		const found = list.getByRole('option');
		const held = async () => (await rawCall(page, 'node state', { node: uid })).result.text as string;

		// The node is born with one scan; to open the list asks for the second, with no press more.
		await face.click();
		await expect(found).toHaveText(['found 1', 'found 2']);
		// The list stays open over a scan asked from inside it.
		await page.getByRole('button', { name: 'Scan again' }).click();
		await expect(found).toHaveText(['found 1', 'found 2', 'found 3']);
		await found.nth(1).click();
		await expect(list).toHaveCount(0);
		await expect(face).toHaveText('found 2');
		await expect.poll(held).toContain('io.device = "found 2"');

		// By the keys: an arrow opens the list lit on the held option, and Enter takes the lit one.
		await expect(face).toBeFocused();
		await page.keyboard.press('ArrowDown');
		await expect(list).toBeFocused();
		await expect(found.nth(1)).toHaveAttribute('aria-selected', 'true');
		await page.keyboard.press('ArrowDown');
		await page.keyboard.press('Enter');
		await expect(face).toHaveText('found 3');
		await expect.poll(held).toContain('io.device = "found 3"');
		// Escape lets the list go without a pick.
		await face.click();
		await page.keyboard.press('Escape');
		await expect(list).toHaveCount(0);
		await expect.poll(held).toContain('io.device = "found 3"');
	} finally {
		await rawCall(page, 'session new');
	}
});

test('an unfolded signal param is told to run its node, and an audio param has no such switch', async ({ page }) => {
	await openApp(page);
	try {
		const unfold = async (name: string) => {
			const field = page.getByTestId(`param-field-${name}`);
			await field.scrollIntoViewIfNeeded();
			await field.getByRole('button', { name, exact: true }).click();
			await expect(field.getByTestId('param-mode')).toBeVisible();
			return field;
		};
		const lfo = await addReadyNode(page, 'LFO', [300, 60]);
		await selectNode(page, lfo);
		const runs = (await unfold('frequency')).getByTestId('param-trigger');
		const held = async () => (await nodeParams(page, lfo))?.lfo.frequency.trigger;
		await expect(runs).toHaveAttribute('aria-pressed', 'false');
		await runs.click();
		await expect(runs).toHaveAttribute('aria-pressed', 'true');
		await expect.poll(held).toBe(true);
		await runs.click();
		await expect(runs).toHaveAttribute('aria-pressed', 'false');
		await expect.poll(held).toBe(false);

		// An audio node runs on its clock: a param of it has a source and no switch.
		const osc = await addReadyNode(page, 'audio:Osc', [300, 260]);
		await selectNode(page, osc);
		await expect((await unfold('pitch')).getByTestId('param-trigger')).toHaveCount(0);
	} finally {
		await resetPatch(page);
	}
});
