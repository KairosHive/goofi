// One state machine, built with the pointer the project gives: two boxes from a double-click or a
// held finger, a transition dragged from one box's edge to the other, and everything else in the
// score beside the canvas — the states as columns, the attributes as rows, every cell a slider a
// drag paints across, a row's cog for the attribute's curve, a cell's for the classic widget, the
// settings of the selected states and transitions side by side under the rows, the playheads
// listed under those — and the dot that crosses when a transition is fired. Runs on the desktop
// and the phone, and sweeps the scene. A second test, desktop only, wires groups: a fan out of a
// selection, a fan into one, all to all, a chain across boxes with Alt, several states at once, and a
// copy pasted. A third drops a box on a node's param row to map it, completes an expression with
// Tab in a param's editor, and sends the Delete key to the active panel alone.

import { test, expect, type Locator, type Page } from '@playwright/test';
import { splitRight, openApp, setPanelType } from '../lib/app';
import { addReadyNode, dropOnRow, nodeParams, nodes, selectNode } from '../lib/goofi';
import { expectIntact } from '../lib/invariants';
import { backendDoc, rawCall } from '../lib/raw';
import { swipe, touchSession } from '../lib/touch';

/** A drag from `start` to `end` with the project's pointer. A finger comes to rest before it
 * lifts, or Chromium reads a fling and eats the tap that follows. */
async function dragPoints(page: Page, hasTouch: boolean, start: { x: number; y: number }, end: { x: number; y: number }): Promise<void> {
	if (hasTouch) return swipe(page, start, end);
	await page.mouse.move(start.x, start.y);
	await page.mouse.down();
	await page.mouse.move(end.x, end.y, { steps: 8 });
	await page.mouse.up();
}

/** A drag from a point on `from`'s right edge to a point well off `to`'s centre. */
async function drag(page: Page, hasTouch: boolean, from: Locator, to: Locator): Promise<void> {
	const [a, b] = await Promise.all([from.boundingBox(), to.boundingBox()]);
	await dragPoints(page, hasTouch, { x: a!.x + a!.width - 3, y: a!.y + a!.height / 2 }, { x: b!.x + b!.width * 0.25, y: b!.y + b!.height * 0.4 });
}

/** A press on a cell at `fraction` of its height from the bottom: what a slider's value is. */
async function paint(page: Page, hasTouch: boolean, cell: Locator, fraction: number, to?: Locator): Promise<void> {
	const a = (await cell.boundingBox())!;
	const start = { x: a.x + a.width / 2, y: a.y + a.height * (1 - fraction) };
	const b = to ? (await to.boundingBox())! : a;
	await dragPoints(page, hasTouch, start, { x: b.x + b.width / 2, y: b.y + b.height * (1 - fraction) });
}

/** The manager's machine named `name`, keyed the way the test spells it: its states and attributes
 * by name, what a state or a transition sets by attribute name, a transition's ends by state name. The
 * document keys each by an id the manager mints; the machine's own is `id` here. */
async function machineNamed(page: Page, name: string): Promise<any> {
	const [id, m] = Object.entries<any>((await backendDoc(page)).machines).find(([, m]) => m.name === name)!;
	const attr = (a: string): string => m.attributes?.[a]?.name ?? a;
	const state = (s: string): string => m.states?.[s]?.name ?? s;
	const by = (map: Record<string, any> | undefined, key: (k: string) => string, value = (v: any): any => v): Record<string, any> | undefined =>
		map && Object.fromEntries(Object.entries(map).map(([k, v]) => [key(k), value(v)]));
	return {
		...m,
		id,
		attributes: by(m.attributes, attr),
		states: by(m.states, state, (s) => ({ ...s, values: by(s.values, attr), envelopes: by(s.envelopes, attr), exit_values: by(s.exit_values, attr), value_expressions: by(s.value_expressions, attr) })),
		transitions: by(m.transitions, (t) => t, (t) => ({ ...t, from: state(t.from), to: state(t.to), values: by(t.values, attr) }))
	};
}

test('a machine is built by gesture, scored as columns and rows, and its playhead crosses on a tap', async ({ page, hasTouch }) => {
	await openApp(page);
	const press = (l: Locator): Promise<void> => (hasTouch ? l.tap() : l.click());
	try {
		// A machine panel on a patch without a machine starts one, and shows it.
		await setPanelType(page, 'machine');
		const panel = page.getByTestId('machine-panel');
		await expect(panel).toHaveAttribute('data-machine', 'machine0');
		const score = page.getByTestId('machine-inspector');
		const tabs = panel.getByTestId('machine-tabs');

		// Two states, each from a double-click or a held finger on the bare canvas.
		const pane = panel.locator('.svelte-flow__pane');
		const box = (await pane.boundingBox())!;
		const addState = async (at: { x: number; y: number }, card: Locator): Promise<void> => {
			if (hasTouch) {
				const touch = await touchSession(page);
				await touch.down(at);
				await expect(card, 'the held finger added a state').toBeVisible();
				await touch.up();
			} else {
				await page.mouse.dblclick(at.x, at.y);
				await expect(card).toBeVisible();
			}
		};
		const card0 = page.getByTestId('state-card-state0');
		const card1 = page.getByTestId('state-card-state1');
		// The cards sit apart on a diagonal of the canvas the score leaves; a card is wider than
		// half a phone, so the phone zooms out first.
		if (hasTouch) for (let i = 0; i < 3; i++) await press(panel.locator('.svelte-flow__controls-zoomout'));
		await addState({ x: box.x + box.width * 0.3, y: box.y + box.height * 0.15 }, card0);
		await expect(score).toHaveAttribute('data-order', 'state0');
		await addState({ x: box.x + box.width * 0.7, y: box.y + box.height * 0.45 }, card1);
		const column0 = score.getByTestId('column-state0');
		const column1 = score.getByTestId('column-state1');
		await expect(column1).toBeVisible();

		// A transition dragged from one box's edge into the other shows its label on the canvas.
		// A new box draws evenly among its transitions out, every second, and the machine's playhead
		// rests in this one: the position stands still until the box holds, so only a fire moves it.
		await rawCall(page, 'clock set', { playing: false });
		await drag(page, hasTouch, card0, card1);
		const label = page.getByTestId('transition-t1');
		await expect(label).toHaveText('100% 1s');
		await rawCall(page, 'machine state edit', { machine: 'machine0', name: 'state0', noop: 1, weights: { t1: 0 } });
		await expect(label).toHaveText('0% 1s');
		await rawCall(page, 'clock set', { playing: true });

		// The rim a transition is drawn from is as deep on every side and lights under the pointer;
		// a line in flight snaps to a box exactly where the box lights, and nowhere else.
		if (!hasTouch) {
			const [b0, b1] = [(await card0.boundingBox())!, (await card1.boundingBox())!];
			const k = b1.width / 240;
			const mid = { x: b1.x + b1.width / 2, y: b1.y + b1.height / 2 };
			const inside = (d: number): { x: number; y: number }[] => [
				{ x: mid.x, y: b1.y + d * k },
				{ x: mid.x, y: b1.y + b1.height - d * k },
				{ x: b1.x + d * k, y: mid.y },
				{ x: b1.x + b1.width - d * k, y: mid.y }
			];
			const onRim = (p: { x: number; y: number }): Promise<boolean> =>
				page.evaluate(({ x, y }) => document.elementFromPoint(x, y)?.classList.contains('svelte-flow__handle') ?? false, p);
			for (const p of inside(4)) expect(await onRim(p), 'the rim is 4 px inside every edge').toBe(true);
			for (const p of inside(13)) expect(await onRim(p), 'the rim is 13 px inside every edge').toBe(true);
			for (const p of inside(20)) expect(await onRim(p), 'the rim has ended 20 px inside every edge').toBe(false);
			for (const p of inside(-4)) expect(await onRim(p), 'the rim reaches 4 px past every edge').toBe(true);
			for (const p of inside(-10)) expect(await onRim(p), 'the rim has ended 10 px past every edge').toBe(false);
			const port1 = card1.locator('.port');
			const shade = (): Promise<string> => port1.evaluate((el) => getComputedStyle(el, '::before').boxShadow);
			await page.mouse.move(0, 0);
			const idle = await shade();
			await page.mouse.move(inside(4)[1].x, inside(4)[1].y);
			await expect.poll(shade, { message: 'the pointer in the rim lights it' }).not.toBe(idle);

			await page.mouse.move(0, 0);
			const look = (): Promise<{ ring: string; snapped: boolean }> =>
				card1.evaluate((el) => ({ ring: getComputedStyle(el).borderTopColor, snapped: el.querySelector('.port')!.classList.contains('valid') }));
			const plain = (await look()).ring;
			const from = { x: b0.x + b0.width - 3, y: b0.y + b0.height / 2 };
			await page.mouse.move(from.x, from.y);
			await page.mouse.down();
			for (const [at, on] of [
				[{ x: mid.x, y: b1.y - 30 * k }, false],
				[{ x: b1.x + b1.width + 6 * k, y: mid.y }, false],
				[{ x: b1.x + b1.width - 3 * k, y: b1.y + b1.height - 3 * k }, true],
				[mid, true],
				[{ x: mid.x, y: b1.y + b1.height + 30 * k }, false]
			] as const) {
				await page.mouse.move(at.x, at.y, { steps: 4 });
				await expect
					.poll(async () => { const l = await look(); return { lit: l.ring !== plain, snapped: l.snapped }; }, { message: `the box lights and the line snaps together at ${Math.round(at.x)},${Math.round(at.y)}` })
					.toEqual({ lit: on, snapped: on });
			}
			// Let go on bare canvas: no transition.
			await page.mouse.up();
			await expect(page.getByTestId('transition-t2')).toHaveCount(0);
		}

		// A box's name selects it: its column lights in the score, and its settings open under the
		// rows, as wide as the score. Under them, a section of its own, the transitions that join it.
		const name0 = card0.getByTestId('state-card-name');
		const name1 = card1.getByTestId('state-card-name');
		const states = score.getByTestId('machine-states');
		const transitions = score.getByTestId('machine-transitions');
		const form0 = states.locator('[data-testid="state-form"][data-state="state0"]');
		const form1 = states.locator('[data-testid="state-form"][data-state="state1"]');
		const formT1 = transitions.locator('[data-testid="machine-transition"][data-transition="t1"]');
		await press(name0);
		await expect(column0).toHaveAttribute('data-selected', 'true');
		await expect(form0).toBeVisible();
		await expect(states.getByTestId('state-form')).toHaveCount(1);
		await expect(formT1.getByTestId('transition-title')).toHaveText('state0 → state1');
		await expect(form0.getByTestId('machine-transition'), 'a state form holds no transition').toHaveCount(0);
		const [wide, room] = [(await form0.boundingBox())!, (await states.boundingBox())!];
		expect(wide.width, 'one form fills its section').toBeGreaterThan(room.width - 2);
		expect((await transitions.boundingBox())!.y, 'the transitions are a section under the states').toBeGreaterThanOrEqual(room.y + room.height - 1);
		// The pointer on a box, a line, a column or a form is one hover: each lights the others.
		if (!hasTouch) {
			await form0.hover();
			await expect(card0).toHaveClass(/\blit\b/);
			await expect(column0).toHaveClass(/\blit\b/);
			await card0.getByTestId('state-card-name').hover();
			await expect(form0).toHaveClass(/\blit\b/);
			await formT1.hover();
			await expect(label).toHaveClass(/\blit\b/);
			await expect(form0).not.toHaveClass(/\blit\b/);
			await label.hover();
			await expect(formT1).toHaveClass(/\blit\b/);
			await column0.hover();
			await expect(formT1).not.toHaveClass(/\blit\b/);
			// The line itself, a fifth of the way along, clear of its label.
			const on = await page.locator('.svelte-flow__edge[data-id="t1"] .svelte-flow__edge-path').evaluate((el) => {
				const path = el as SVGPathElement;
				const p = path.getPointAtLength(path.getTotalLength() * 0.2).matrixTransform(path.getScreenCTM()!);
				return { x: p.x, y: p.y };
			});
			await page.mouse.move(on.x, on.y);
			await expect(formT1).toHaveClass(/\blit\b/);
			await expect(label).toHaveClass(/\blit\b/);
			await page.mouse.move(0, 0);
		}
		// The box says its facts: how it decides, how often, what it sets and its ways out.
		await expect(card0.locator('[data-fact="mode"]')).toHaveText('rand');
		await expect(card0.locator('[data-fact="out"]')).toHaveText('1');

		// The machine was born with a playhead, and the first state made is where it starts: the
		// list under the rows says its name, where it is and where it starts.
		const dot = page.getByTestId('playhead-dot');
		await expect(dot).toHaveAttribute('data-state', 'state0');
		await expect(card0.getByTestId('state-card-start')).toHaveAttribute('data-playhead', 'playhead0');
		const listed = score.getByTestId('playhead-playhead0');
		const start = listed.getByTestId('playhead-start').locator('option:checked');
		await expect(listed.getByTestId('playhead-name')).toHaveText('playhead0');
		await expect(listed.getByTestId('playhead-state')).toHaveText('state0');
		await expect(start).toHaveText('state0');
		// Another is born from the list, in the selected state, and leaves by its own button.
		await press(score.getByTestId('machine-add-playhead'));
		const second = score.getByTestId('playhead-playhead1');
		await expect(second.getByTestId('playhead-start').locator('option:checked')).toHaveText('state0');
		await press(second.getByTestId('playhead-remove'));
		await expect(second).toHaveCount(0);

		// A transition picked on the canvas shows its settings alone. Its fire button moves the
		// playhead: the dot rests in the target state, and the list follows it.
		await press(label);
		await expect(score).toHaveAttribute('data-open', 't1');
		await expect(formT1.getByTestId('transition-title')).toHaveText('state0 → state1');
		await expect(score.getByTestId('state-form')).toHaveCount(0);
		await press(formT1.getByTestId('transition-fire'));
		// The move takes a second: the dot is in flight on the transition's line, then at rest.
		await expect(dot).toHaveAttribute('data-flying', 'true');
		await expect(dot).toHaveAttribute('data-flying', 'false');
		await expect(dot).toHaveAttribute('data-state', 'state1');
		await expect(listed.getByTestId('playhead-state')).toHaveText('state1');
		await expect(start).toHaveText('state0');
		const popover = page.getByTestId('score-popover');

		// A name typed at the score's foot is a new attribute: a row, set in the selected state and
		// unset in the other. A press on a cell sets its value where the pointer is; a drag across
		// the columns paints each; unset in its last state, the attribute leaves the machine.
		const machineState = (): Promise<any> => machineNamed(page, 'machine0');
		await press(name1);
		const newName = score.getByTestId('attribute-name-new');
		await newName.fill('gain');
		await newName.press('Enter');
		const row = score.getByTestId('row-gain');
		const gain0 = score.getByTestId('cell-gain-state0');
		const gain1 = score.getByTestId('cell-gain-state1');
		await expect(gain1).toHaveAttribute('data-set', 'true');
		await expect(gain0).toHaveAttribute('data-set', 'false');
		await expect(newName).toHaveValue('');
		await paint(page, hasTouch, gain1, 0.7);
		await expect.poll(async () => (await machineState()).states.state1.values?.gain).toBeGreaterThan(0.6);
		expect((await machineState()).states.state1.values.gain).toBeLessThan(0.8);
		await paint(page, hasTouch, gain1, 0.3, gain0);
		await expect(gain0).toHaveAttribute('data-set', 'true');
		await expect.poll(async () => Object.values((await machineState()).states).map((s: any) => Math.round(s.values?.gain * 10))).toEqual([3, 3]);
		// That paint was ONE step: undo takes both cells back.
		await press(page.getByTestId('topbar-undo'));
		await expect(gain0).toHaveAttribute('data-set', 'false');
		await expect.poll(async () => Math.round((await machineState()).states.state1.values?.gain * 10)).toBe(7);
		// A cell's cog: the classic widget, and unset.
		await press(gain1.getByTestId('cell-settings'));
		await expect(popover).toHaveAttribute('data-kind', 'cell');
		await popover.getByTestId('param-slider').locator('input').fill('0.5');
		await expect.poll(async () => (await machineState()).states.state1.values?.gain).toBeCloseTo(0.5);
		// A cell its state does not set is an empty box; a set one reads its value.
		await expect(gain0.getByTestId('cell-readout')).toHaveCount(0);
		await expect(gain1.getByTestId('cell-readout')).toHaveText('0.50');
		// A cell's source is its value or an expression in its place: E seeds one from the value,
		// the cell shows its text and takes no paint, and C gives the value back.
		const source = async (): Promise<string | undefined> => (await machineState()).states.state1.value_expressions?.gain;
		await press(popover.getByTestId('param-mode-expression'));
		await expect.poll(source).toBe('0.5');
		const editor = popover.getByTestId('param-expr-input');
		await editor.click();
		await page.keyboard.press('Control+a');
		await page.keyboard.type('me.gain / 2');
		await page.keyboard.press('Enter');
		await expect.poll(source).toBe('me.gain / 2');
		await expect(gain1).toHaveAttribute('data-source', 'expression');
		await expect(gain1.getByTestId('cell-expression')).toHaveText('me.gain / 2');
		await expect(gain1.getByTestId('cell-readout')).toHaveCount(0);
		await page.keyboard.press('Escape');
		await expect(page.locator('[data-testid="expr-window"]:visible')).toHaveCount(0);
		await page.keyboard.press('Escape');
		await expect(popover).toHaveCount(0);
		await paint(page, hasTouch, gain1, 0.3, gain0);
		await expect.poll(async () => Math.round((await machineState()).states.state0.values?.gain * 10)).toBe(3);
		expect((await machineState()).states.state1.values.gain).toBeCloseTo(0.5);
		await press(page.getByTestId('topbar-undo'));
		await expect(gain0).toHaveAttribute('data-set', 'false');
		await press(gain1.getByTestId('cell-settings'));
		await press(popover.getByTestId('param-mode-constant'));
		await expect.poll(source).toBeUndefined();
		await expect(gain1).toHaveAttribute('data-source', 'constant');
		await expect(gain1.getByTestId('cell-readout')).toHaveText('0.50');
		// The envelope a value plays on arrival is edited where it is switched on: its knobs, and
		// its numbers under them as one list (L) or a field per stage (I).
		const envelope = async (): Promise<number[] | undefined> => (await machineState()).states.state1.envelopes?.gain;
		await press(popover.getByTestId('state-envelope'));
		await expect.poll(async () => (await envelope())?.length).toBe(4);
		const shape = popover.getByTestId('state-attribute-envelope');
		await expect(shape.locator('.ui-knob')).toHaveCount(4);
		await shape.getByTestId('envelope-list').fill('[0.1, 0.2, 0.5, 0.4]');
		await shape.getByTestId('envelope-list').press('Enter');
		await expect.poll(envelope).toEqual([0.1, 0.2, 0.5, 0.4]);
		await press(shape.getByTestId('param-view-individual'));
		await expect(shape.getByTestId('envelope-list')).toHaveCount(0);
		await expect(shape.locator('.ui-knob')).toHaveCount(4);
		await shape.getByTestId('envelope-attack').fill('0.3');
		await shape.getByTestId('envelope-attack').press('Enter');
		await expect.poll(envelope).toEqual([0.3, 0.2, 0.5, 0.4]);
		await press(shape.getByTestId('param-view-list'));
		await expect(shape.getByTestId('envelope-list')).toHaveValue('[0.3, 0.2, 0.5, 0.4]');
		await press(popover.getByTestId('cell-unset'));
		await expect(row).toHaveCount(0);
		await expect(popover).toHaveCount(0);
		await expect.poll(async () => (await machineState()).attributes?.gain).toBeUndefined();

		// Both columns selected: a paint in one lands in both as one step.
		const pick = async (l: Locator): Promise<void> => (hasTouch ? l.tap() : l.click({ modifiers: ['Shift'] }));
		const multi = async (): Promise<void> => {
			if (!hasTouch) return;
			await press(page.getByTestId('topbar-overflow'));
			await press(page.getByText('Multi-select mode'));
		};
		await newName.fill('gain');
		await newName.press('Enter');
		await expect(gain1).toHaveAttribute('data-set', 'true');
		await multi();
		await pick(column0.getByTestId('column-pick'));
		await expect(score).toHaveAttribute('data-count', '2');
		// The settings of both stand side by side, in column order, and a setting is level across them.
		await form1.scrollIntoViewIfNeeded();
		const [mode0, mode1] = [(await form0.getByTestId('state-mode').boundingBox())!, (await form1.getByTestId('state-mode').boundingBox())!];
		expect(mode1.x, 'the second form is beside the first').toBeGreaterThan(mode0.x + mode0.width);
		expect(Math.abs(mode1.y - mode0.y), 'one setting, one row').toBeLessThan(1);
		await gain1.scrollIntoViewIfNeeded();
		await paint(page, hasTouch, gain1, 0.3);
		await expect.poll(async () => Object.values((await machineState()).states).map((s: any) => Math.round(s.values?.gain * 10))).toEqual([3, 3]);
		await press(page.getByTestId('topbar-undo'));
		await expect.poll(async () => Object.values((await machineState()).states).map((s: any) => s.values?.gain)).toEqual([undefined, 0]);
		// The row's head is one button: it shows the attribute's kind and name, and opens its settings.
		// The curve is set there: a preset picked from the strip, or a curve of its own points. A
		// press on the square adds a point, and the ✕ takes it out again.
		const rowHead = row.getByTestId('row-settings');
		await expect(rowHead).toHaveAttribute('data-face', 'number');
		await expect(rowHead).toContainText('gain');
		await press(rowHead);
		await expect(popover).toHaveAttribute('data-kind', 'attribute');
		await press(popover.getByTestId('attribute-curve').locator('button'));
		const curveOf = async (): Promise<any> => (await machineState()).attributes.gain.curve;
		await press(page.getByTestId('curve-preset').getByText('easing'));
		await expect.poll(curveOf).toBe('easing');
		const square = page.getByTestId('curve-square');
		const squared = (await square.boundingBox())!;
		const spot = { x: squared.width * 0.5, y: squared.height * 0.2 };
		await (hasTouch ? square.tap({ position: spot }) : square.click({ position: spot }));
		await expect.poll(async () => (await curveOf()).custom?.length).toBe(3);
		const added = (await curveOf()).custom[1];
		expect(added[0], 'the point is where the press was').toBeGreaterThan(0.4);
		expect(added[0]).toBeLessThan(0.6);
		expect(added[1]).toBeGreaterThan(0.7);
		expect(added[1]).toBeLessThan(0.9);
		await expect(page.getByTestId('curve-point')).toHaveCount(3);
		await press(page.getByTestId('curve-remove'));
		await expect.poll(async () => (await curveOf()).custom.length).toBe(2);
		// A press on the settings the editor was opened from is outside the editor: it closes, and
		// the settings stay.
		const beside = await popover.evaluate((el) => {
			for (const c of el.querySelectorAll('[data-testid="attribute-name"], .form-name')) {
				const r = c.getBoundingClientRect();
				const at = { x: r.left + r.width / 2, y: r.top + r.height / 2 };
				if (el.contains(document.elementFromPoint(at.x, at.y))) return at;
			}
			return null;
		});
		expect(beside, 'a part of the settings shows beside the curve editor').not.toBeNull();
		await (hasTouch ? page.touchscreen.tap(beside!.x, beside!.y) : page.mouse.click(beside!.x, beside!.y));
		await expect(page.getByTestId('curve-preset')).toHaveCount(0);
		await expect(popover).toBeVisible();
		await page.keyboard.press('Escape');
		await expect(popover).toHaveCount(0);
		await multi();
		await press(name0);
		await expect(score).toHaveAttribute('data-count', '1');

		// A box decides each interval, set in its settings: a share typed in a transition's form moves
		// the wait with it so they sum to one.
		const decision = async (): Promise<{ noop: number; weights: Record<string, number>; interval: number; mode: string }> =>
			(await machineState()).states.state0;
		const shareT1 = formT1.getByTestId('transition-share').getByTestId('param-number');
		await shareT1.fill('0.6');
		await shareT1.press('Enter');
		await expect.poll(async () => (await decision()).weights.t1).toBeCloseTo(0.6);
		expect((await decision()).noop).toBeCloseTo(0.4);
		// The interval is typed: the column is then wider than the other, as the edge drag below needs.
		const interval = form0.getByTestId('state-interval').getByTestId('param-number');
		await interval.fill('1.05');
		await interval.press('Enter');
		await expect.poll(async () => (await decision()).interval).toBeCloseTo(1.05);
		// The column's edge, dragged right, lengthens the interval: the column grows with it.
		await column0.scrollIntoViewIfNeeded();
		const before = (await column0.boundingBox())!;
		const edge = (await column0.getByTestId('column-edge').boundingBox())!;
		const was = (await decision()).interval;
		await dragPoints(page, hasTouch, { x: edge.x + edge.width / 2, y: edge.y + edge.height / 2 }, { x: edge.x + edge.width / 2 + 40, y: edge.y + edge.height / 2 });
		await expect.poll(async () => (await decision()).interval).toBeGreaterThan(was);
		await expect.poll(async () => (await column0.boundingBox())!.width).toBeGreaterThan(before.width);

		// A state's own settings: the order of its transitions out, a range for its interval, and
		// what it sets on exit. A transition's: the turn its condition waits for and what it sets;
		// one back into its own state can be internal, and then takes no time.
		await rawCall(page, 'machine transition add', { machine: 'machine0', from: 'state0', to: 'state0' });
		const formT2 = transitions.locator('[data-testid="machine-transition"][data-transition="t2"]');
		const order = form0.getByTestId('state-order');
		await order.scrollIntoViewIfNeeded();
		await expect(order.locator('li')).toHaveCount(2);
		await press(order.getByTestId('order-down').first());
		await expect.poll(async () => (await decision() as any).order).toEqual(['t2', 't1']);
		await expect(order.locator('li').first()).toHaveAttribute('data-transition', 't2');
		await press(form0.getByTestId('state-interval-range'));
		const longest = form0.getByTestId('state-interval-max').getByTestId('param-number');
		await longest.fill('3');
		await longest.press('Enter');
		await expect.poll(async () => ((await decision()).interval as any).max).toBe(3);
		await expect(card0.locator('[data-fact="interval"]')).toContainText('–3.00s');
		await press(form0.getByTestId('state-interval-range'));
		await expect.poll(async () => typeof (await decision()).interval).toBe('number');
		await press(form0.getByTestId('state-exit-add'));
		await press(page.getByRole('menuitem', { name: 'gain' }));
		await expect.poll(async () => (await machineState()).states.state0.exit_values?.gain).toBe(0);
		await press(form0.getByTestId('state-exit-clear'));
		await expect.poll(async () => (await machineState()).states.state0.exit_values).toBeUndefined();
		const wired = async (id: string): Promise<any> => (await machineState()).transitions[id];
		await formT2.scrollIntoViewIfNeeded();
		await expect(formT1.getByTestId('transition-internal')).toHaveCount(0);
		await press(formT2.getByTestId('transition-internal'));
		await expect.poll(async () => [(await wired('t2')).internal, (await wired('t2')).duration]).toEqual([true, 0]);
		await expect(formT2.getByTestId('transition-duration')).toHaveCount(0);
		await press(formT2.getByTestId('transition-values-add'));
		await press(page.getByRole('menuitem', { name: 'gain' }));
		await expect.poll(async () => (await wired('t2')).values?.gain).toBe(0);
		await expect(formT2.getByTestId('transition-edge')).toHaveCount(0);
		await press(formT2.getByTestId('transition-condition'));
		await page.keyboard.type('t > 5');
		await page.keyboard.press('Enter');
		await expect.poll(async () => (await wired('t2')).condition).toBe('t > 5');
		// Escape closes the editor's window, which stands over the row below it.
		await page.keyboard.press('Escape');
		await expect(page.locator('[data-testid="expr-window"]:visible')).toHaveCount(0);
		await press(formT2.getByTestId('transition-edge-falling'));
		await expect.poll(async () => (await wired('t2')).edge).toBe('falling');
		await rawCall(page, 'machine transition remove', { machine: 'machine0', id: 't2' });
		await expect.poll(async () => (await decision() as any).order).toEqual(['t1']);

		// A transition back the other way: picked by its label, the Delete key takes it.
		await rawCall(page, 'machine transition add', { machine: 'machine0', from: 'state1', to: 'state0' });
		const back = page.getByTestId('transition-t2');
		await press(name0);
		await expect(back).toBeVisible();
		await press(back);
		await expect(page.locator('.svelte-flow__edge.selected')).toHaveAttribute('data-id', /t2/);
		await page.keyboard.press('Delete');
		await expect(back).toHaveCount(0);

		// The seed in the canvas's corner is a label until it is pressed: a number typed is the machine's.
		await press(panel.getByTestId('machine-seed'));
		await panel.getByTestId('machine-seed-input').fill('7');
		await panel.getByTestId('machine-seed-input').press('Enter');
		await expect.poll(async () => (await machineState()).seed).toBe(7);
		await expect(panel.getByTestId('machine-seed')).toHaveText('7');

		// The tabs' ＋ starts a second machine and shows it; its ✕ removes it and the first comes back.
		// The last tab's ✕ leaves a fresh empty machine, as a new panel on a new patch gets one.
		await press(tabs.locator('.ui-tab-add'));
		await expect(panel).toHaveAttribute('data-machine', 'machine1');
		await press(tabs.locator('.ui-tab.active .ui-tab-close'));
		await expect(panel).toHaveAttribute('data-machine', 'machine0');
		await expect(card0).toBeVisible();
		await press(tabs.locator('.ui-tab.active .ui-tab-close'));
		await expect(card0).toHaveCount(0);
		await expect(tabs.locator('[role=tab]')).toHaveCount(1);
		await expect(panel).toHaveAttribute('data-machine', 'machine1');

		await expectIntact(page, 'the machine panel');
	} finally {
		await rawCall(page, 'session new');
	}
});

test('a selection is wired as a group, chained across boxes, added by the handful, and pasted', async ({ page, hasTouch }) => {
	test.skip(hasTouch, 'group wiring is a mouse drag with a modifier and a quick pick; the phone has the menu');
	await openApp(page);
	try {
		await setPanelType(page, 'machine');
		const panel = page.getByTestId('machine-panel');
		await expect(panel).toHaveAttribute('data-machine', 'machine0');
		const score = page.getByTestId('machine-inspector');
		const machineState = (): Promise<any> => machineNamed(page, 'machine0');
		const wires = async (): Promise<string[]> => Object.values((await machineState()).transitions ?? {}).map((t: any) => `${t.from}>${t.to}`).sort();
		const card = (s: string): Locator => page.getByTestId(`state-card-${s}`);
		const name = (s: string): Locator => card(s).getByTestId('state-card-name');
		const fit = (): Promise<void> => panel.locator('.svelte-flow__controls-fitview').click();

		// The cluster's + adds several states at once, chained, as ONE step; a new one is selected.
		await panel.locator('.svelte-flow__pane').hover();
		await page.getByTestId('add-states').click();
		const count = page.getByTestId('add-states-count');
		await count.fill('4');
		await count.press('Enter');
		await page.getByTestId('add-states-go').click();
		await expect(score).toHaveAttribute('data-order', /state0 state1 state2 state3/);
		await expect.poll(wires).toEqual(['state0>state1', 'state1>state2', 'state2>state3']);
		await fit();

		// Two selected, a line from one of them to a third: both go to it. A line from a fourth into
		// the pair: it goes to both. A line between the two: all to all is offered, and taken.
		await name('state0').click();
		await name('state1').click({ modifiers: ['Shift'] });
		await expect(score).toHaveAttribute('data-count', '2');
		await drag(page, false, card('state1'), card('state3'));
		await expect.poll(wires).toEqual(['state0>state1', 'state0>state3', 'state1>state2', 'state1>state3', 'state2>state3']);
		await drag(page, false, card('state2'), card('state0'));
		await expect.poll(wires).toEqual(['state0>state1', 'state0>state3', 'state1>state2', 'state1>state3', 'state2>state0', 'state2>state1', 'state2>state3']);
		await drag(page, false, card('state0'), card('state1'));
		const ask = page.getByTestId('quick-pick');
		await expect(ask.getByRole('option', { name: /All to all/ })).toBeVisible();
		await ask.getByRole('option', { name: /All to all/ }).click();
		await expect.poll(wires).toContain('state1>state0');
		await expect(ask).toHaveCount(0);

		// A chain: with Alt held, a line dragged across boxes wires each to the next it crosses. What
		// it will add is drawn while it flies; Escape drops all of it, and the release adds nothing.
		await rawCall(page, 'session new');
		await setPanelType(page, 'machine');
		await expect(panel).toHaveAttribute('data-machine', 'machine0');
		for (const [s, x] of [['a', 0], ['b', 360], ['c', 720]] as const) await rawCall(page, 'machine state add', { machine: 'machine0', name: s, pos: [x, 0] });
		await fit();
		await panel.locator('.svelte-flow__pane').hover();
		await expect(page.getByTestId('chain-tool')).toHaveCount(0);
		const [a, b, c] = await Promise.all([card('a').boundingBox(), card('b').boundingBox(), card('c').boundingBox()]);
		const ahead = panel.locator('.svelte-flow__edge-path.preview');
		const across = async (): Promise<void> => {
			await page.mouse.move(a!.x + a!.width - 3, a!.y + a!.height / 2);
			await page.mouse.down();
			await page.mouse.move(b!.x + b!.width / 2, b!.y + b!.height / 2, { steps: 10 });
			await expect(ahead).toHaveCount(1);
			await page.mouse.move(c!.x + c!.width * 0.3, c!.y + c!.height * 0.4, { steps: 10 });
			await expect(ahead).toHaveCount(2);
		};
		await page.keyboard.down('Alt');
		await across();
		expect(await wires(), 'a line in flight has added nothing').toEqual([]);
		await page.keyboard.press('Escape');
		await expect(ahead).toHaveCount(0);
		await expect(panel.locator('.svelte-flow__connection')).toHaveCount(0);
		await expect(panel.locator('.svelte-flow__node.selected'), 'Escape is the line\'s, not a selection key of the box').toHaveCount(0);
		await page.mouse.up();
		// Past the chain off the boxes' end, the loose end follows the pointer and the release still wires.
		await across();
		await page.mouse.move(c!.x + c!.width / 2, c!.y + c!.height + 80, { steps: 6 });
		await expect(page.getByTestId('chain-tail')).toHaveCount(1);
		await expect(ahead).toHaveCount(2);
		await page.mouse.up();
		await page.keyboard.up('Alt');
		await expect.poll(wires).toEqual(['a>b', 'b>c']);
		await expect(ahead).toHaveCount(0);

		// A copy of two boxes and the wire between them, pasted on the canvas: the copies are selected.
		await name('a').click();
		await name('b').click({ modifiers: ['Shift'] });
		await page.keyboard.press('Control+c');
		const pane = (await panel.locator('.svelte-flow__pane').boundingBox())!;
		const aim = { x: pane.x + pane.width / 2, y: pane.y + pane.height * 0.8 };
		await page.mouse.move(aim.x, aim.y);
		await page.keyboard.press('Control+v');
		await expect.poll(async () => Object.keys((await machineState()).states).length).toBe(5);
		await expect.poll(wires).toEqual(['a>b', 'b>c', 'state0>state1']);
		await expect(score).toHaveAttribute('data-count', '2');
		// Two boxes taken out together are one step back.
		const states = async (): Promise<number> => Object.keys((await machineState()).states).length;
		await name('state0').click();
		await name('state1').click({ modifiers: ['Shift'] });
		await expect(score).toHaveAttribute('data-count', '2');
		await page.keyboard.press('Delete');
		await expect.poll(states).toBe(3);
		await page.getByTestId('topbar-undo').click();
		await expect.poll(states, 'one undo brings both boxes back').toBe(5);
	} finally {
		await rawCall(page, 'session new');
	}
});

test('a box dropped on a param maps an attribute, Tab completes, and Delete takes the active panel alone', async ({ page, hasTouch }) => {
	test.skip(hasTouch, 'a box onto a row is a mouse drag between two panels; the phone has one');
	await openApp(page);
	try {
		// The editor on the left, a machine on the right: one state that sets two numbers, and the
		// machine's playhead, which starts in it and whose variables a param can read.
		await splitRight(page);
		await setPanelType(page, 'machine', { last: true });
		const panel = page.getByTestId('machine-panel');
		await expect(panel).toHaveAttribute('data-machine', 'machine0');
		const num = { type: 'num', vmin: 0, vmax: 1 };
		await rawCall(page, 'machine attribute add', { machine: 'machine0', name: 'gain', value: 0.5, kind: num });
		await rawCall(page, 'machine attribute add', { machine: 'machine0', name: 'rate', value: 2, kind: { ...num, vmax: 10 } });
		await rawCall(page, 'machine state add', { machine: 'machine0', name: 'state0', values: { gain: 0.5, rate: 2 } });
		expect((await rawCall(page, 'machine playhead edit', { machine: 'machine0', name: 'playhead0', to: 'beat' })).error).toBeUndefined();
		const card = page.getByTestId('state-card-state0');
		await expect(card).toBeVisible();
		const placed = async (): Promise<number[]> => (await machineNamed(page, 'machine0')).states.state0.pos;
		const before = await placed();

		const osc = await addReadyNode(page, 'LFO');
		await selectNode(page, osc);
		const row = page.getByTestId('param-field-frequency');
		await row.scrollIntoViewIfNeeded();

		// The box dragged over the row is a mapping, not a move: the row lights, and the drop offers
		// the attributes the state sets; the one picked maps the row to the playhead's element.
		// The box is back where it was.
		const name = card.getByTestId('state-card-name');
		await dropOnRow(page, name, row);
		// The drop asks which attribute, in a list the keyboard walks: the second row is `rate`.
		const pick = page.getByTestId('quick-pick');
		await expect(pick.getByRole('option', { name: 'rate' })).toBeVisible();
		await page.keyboard.press('ArrowDown');
		await expect(pick.getByRole('option', { name: 'rate' })).toHaveAttribute('aria-selected', 'true');
		await page.keyboard.press('Enter');
		await expect(pick).toHaveCount(0);
		await expect.poll(async () => (await nodeParams(page, osc)).lfo.frequency.expression).toBe("sm('machine0').beat_rate");
		expect(await placed()).toEqual(before);

		// In the row's editor the completion window opens with the focus. Tab takes the option the
		// list has settled on, and Enter commits the line.
		await row.getByRole('button', { name: 'frequency', exact: true }).click();
		const editor = row.getByTestId('param-expr-input');
		await expect(editor).toBeVisible();
		await editor.click();
		const win = page.getByTestId('expr-window');
		await expect(win).toBeVisible();
		await page.keyboard.press('Control+a');
		await page.keyboard.type('vars.machine0.beat_ga');
		await expect(win.locator('.gx-win-list:not(.gx-win-stale) [role=option][aria-selected="true"] .gx-win-label')).toHaveText('beat_gain');
		await page.keyboard.press('Tab');
		await expect(editor).toHaveText('vars.machine0.beat_gain');
		await page.keyboard.press('Enter');
		await expect.poll(async () => (await nodeParams(page, osc)).lfo.frequency.expression).toBe('vars.machine0.beat_gain');

		// Delete goes to the active panel alone: with the box selected in the machine panel it takes
		// the box and leaves the node selected in the editor; with the editor active, the reverse.
		// The playhead starts in the box that goes: its start moves to the one left.
		await rawCall(page, 'machine state add', { machine: 'machine0', name: 'state1' });
		const card1 = page.getByTestId('state-card-state1');
		await expect(card1).toBeVisible();
		await name.click();
		await expect(page.getByTestId('machine-inspector').getByTestId('column-state0')).toHaveAttribute('data-selected', 'true');
		await page.keyboard.press('Delete');
		await expect(card).toHaveCount(0);
		await expect(card1.getByTestId('state-card-start')).toHaveAttribute('data-playhead', 'beat');
		expect((await nodes(page)).some((n) => n.uid === osc)).toBe(true);
		await card1.getByTestId('state-card-name').click();
		await selectNode(page, osc);
		await page.keyboard.press('Delete');
		await expect.poll(async () => (await nodes(page)).some((n) => n.uid === osc)).toBe(false);
		await expect(card1).toBeVisible();
	} finally {
		await rawCall(page, 'session new');
	}
});
