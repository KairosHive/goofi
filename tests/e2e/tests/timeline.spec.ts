// The timeline panel: tracks added from its menus, reordered by a drag, hidden and shown again
// from the bar's list; a note and a keyframe made by a click and moved by a drag; the clock steered
// from the bar and looped in a section dragged on the ruler, the view zoomed by its range bar and
// moved by a wheel, a track resized. On a phone, a held finger is the door onto the menu, a tap
// makes the note, and a finger held on a note or a keyframe opens its menu. What is picked is
// copied, and a paste holds the copy over the lanes, drawn where it would land, until a press
// places it. A track records its input.

import { test, expect, type Locator, type Page } from '@playwright/test';
import { resetPatch, openApp, setPanelType } from '../lib/app';
import { undo } from '../lib/goofi';
import { expectIntact } from '../lib/invariants';
import { backendDoc, rawCall } from '../lib/raw';
import { touchSession } from '../lib/touch';

/** The manager's track named `name`, with its id. */
async function trackNamed(page: Page, name: string): Promise<any> {
	const found = Object.entries<any>((await backendDoc(page)).timeline ?? {}).find(([, t]) => t.name === name);
	return found && { id: found[0], ...found[1] };
}
const clock = async (page: Page, name: string): Promise<number> =>
	(await rawCall(page, 'variable list')).result.variables.find((v: any) => v.name === `clock.${name}`)?.value;

/** A track's setting, in its section beside the lane, which this unfolds where it is folded. */
async function settings(track: Locator, setting: string): Promise<Locator> {
	const beside = track.locator(setting).first();
	if (!(await beside.isVisible())) for (const folded of await track.locator('.groups button[aria-expanded="false"]:visible').all()) await folded.click();
	return beside;
}
/** Pick an option of the track's dropdown named `name`. */
async function choose(track: Locator, name: string, option: string): Promise<void> {
	await (await settings(track, `select[aria-label="${name}"]`)).selectOption(option);
}

/** A drag of `what` by `dx`, `dy` pixels, from its centre. */
async function dragBy(page: Page, what: Locator, dx: number, dy: number): Promise<void> {
	const box = (await what.boundingBox())!;
	const at = { x: box.x + box.width / 2, y: box.y + box.height / 2 };
	await page.mouse.move(at.x, at.y);
	await page.mouse.down();
	await page.mouse.move(at.x + dx, at.y + dy, { steps: 6 });
	await page.mouse.up();
}

test('tracks are added, reordered and hidden', async ({ page, hasTouch }) => {
	test.skip(hasTouch, 'the mouse walk; the finger has the test below');
	await openApp(page);
	const menuItem = (label: string): Locator => page.locator('.context-menu .item', { hasText: label }).first();
	try {
		// The walk begins with the clock at rest at 0, where the view begins, and at a tempo of 60:
		// the timeline counts beats, and a beat is then a second.
		await rawCall(page, 'clock set', { playing: false, time: 0 });
		await rawCall(page, 'variable entry edit', { name: 'clock.bpm', value: 60 });
		await setPanelType(page, 'timeline');
		const panel = page.getByTestId('timeline-panel').first();
		await expect(panel).toContainText('No tracks');

		// The + under the words adds the first track, the bar's + the others, of either kind.
		await panel.getByTestId('timeline-add-first').click();
		await menuItem('Note Track').click();
		for (const kind of ['Curve Track', 'Note Track']) {
			await panel.getByTestId('timeline-add').click();
			await menuItem(kind).click();
		}
		const [keys, bass] = ['track0', 'track2'].map((n) => panel.getByTestId(`track-${n}`));
		await expect(bass).toBeVisible();

		// A track dragged by what it says about itself, onto another, takes that one's place.
		const names = async (): Promise<string[]> => panel.locator('section.track').evaluateAll((all) => all.map((t) => t.querySelector<HTMLInputElement>('.name input, input.name')?.value ?? ''));
		await expect.poll(names).toEqual(['track0', 'track1', 'track2']);
		const [from, onto] = [(await keys.locator('.info').boundingBox())!, (await bass.locator('.info').boundingBox())!];
		// By the column's own edge: the rest of it is fields and buttons, which a press goes into.
		await page.mouse.move(from.x + 1.5, from.y + from.height / 2);
		await page.mouse.down();
		await page.mouse.move(onto.x + 20, onto.y + onto.height / 2, { steps: 8 });
		await page.mouse.up();
		await expect.poll(names).toEqual(['track1', 'track2', 'track0']);
		await rawCall(page, 'timeline track move', { track: 'track0', before: 'track1' });
		await expect.poll(names).toEqual(['track0', 'track1', 'track2']);

		// The button in a track's title opens its menu; a hide there hides it, the bar lists what is
		// hidden, and a pick there shows it again.
		await keys.getByTestId('track-more').click();
		await menuItem('Hide Track').click();
		await expect(keys).toHaveCount(0);
		await expect(panel.getByTestId('timeline-hidden')).toContainText('1 hidden');
		await panel.getByTestId('timeline-hidden').click();
		await menuItem('track0').click();
		await expect(keys).toBeVisible();
		await expect(panel.getByTestId('timeline-hidden')).toHaveCount(0);
	} finally {
		await resetPatch(page);
	}
});

test('notes and keyframes are made, moved and removed by the pointer', async ({ page, hasTouch }) => {
	test.skip(hasTouch, 'the mouse walk; the finger has the test below');
	await openApp(page);
	try {
		// The walk begins with the clock at rest at 0, where the view begins, and at a tempo of 60:
		// the timeline counts beats, and a beat is then a second.
		await rawCall(page, 'clock set', { playing: false, time: 0 });
		await rawCall(page, 'variable entry edit', { name: 'clock.bpm', value: 60 });
		await rawCall(page, 'timeline track add', { kind: 'note', name: 'track0' });
		await rawCall(page, 'timeline track add', { kind: 'curve', name: 'track1' });
		await setPanelType(page, 'timeline');
		const panel = page.getByTestId('timeline-panel').first();
		const [keys, fade] = ['track0', 'track1'].map((n) => panel.getByTestId(`track-${n}`));
		await expect(fade).toBeVisible();

		// A scale dims the keys outside it, and a note made on the lane lands on the scale: of the
		// 25 keys from C3, 14 are not of C pentatonic.
		await choose(keys, 'Scale', 'pentatonic_major');
		await expect(keys.locator('.keys .out')).toHaveCount(14);
		const lane = keys.getByTestId('track-lane');
		const ground = (await lane.boundingBox())!;
		// The lane is cells: the one under the pointer is lit, and one click on it makes a note.
		await lane.hover({ position: { x: ground.width * 0.25, y: ground.height * 0.5 } });
		await expect(lane.getByTestId('track-cell')).toBeVisible();
		await lane.click({ position: { x: ground.width * 0.25, y: ground.height * 0.5 } });
		await expect.poll(async () => (await trackNamed(page, 'track0')).notes.length).toBe(1);
		const born = (await trackNamed(page, 'track0')).notes[0];
		expect(born.at).toBeGreaterThan(0);
		expect([0, 2, 4, 7, 9], 'the note is one of C pentatonic').toContain(born.pitch % 12);
		const note = lane.locator('.note');
		await dragBy(page, note, ground.width * 0.2, 0);
		await expect.poll(async () => (await trackNamed(page, 'track0')).notes[0].at).toBeGreaterThan(born.at);
		expect((await trackNamed(page, 'track0')).notes[0].pitch, 'a level drag keeps the pitch').toBe(born.pitch);
		// A drag across the lane that drifts less than half a cell along it changes the pitch,
		// and leaves the note on the line it had.
		const level = (await trackNamed(page, 'track0')).notes[0];
		await dragBy(page, note, ground.width * 0.004, -ground.height * 0.2);
		await expect.poll(async () => (await trackNamed(page, 'track0')).notes[0].pitch).toBeGreaterThan(level.pitch);
		expect((await trackNamed(page, 'track0')).notes[0].at, 'the drift is no move in time').toBe(level.at);
		// A note's end dragged makes it longer, by whole cells.
		await dragBy(page, note.locator('.end'), ground.width * 0.1, 0);
		await expect.poll(async () => (await trackNamed(page, 'track0')).notes[0].length).toBeGreaterThan(born.length);
		// A picked note's settings are in a menu on the note, which a right click opens. The
		// track's menu stays shut.
		const pickedMenu = page.getByTestId('picked-menu');
		await note.click({ button: 'right' });
		await expect(pickedMenu).toBeVisible();
		await expect(page.locator('.context-menu')).toHaveCount(0);
		expect((await trackNamed(page, 'track0')).notes.length, 'the right press made no note').toBe(1);
		await pickedMenu.getByLabel('Length').fill('2');
		await pickedMenu.getByLabel('Length').press('Enter');
		await expect.poll(async () => (await trackNamed(page, 'track0')).notes[0].length).toBe(2);
		await page.keyboard.press('Escape');
		await expect(pickedMenu).toHaveCount(0);
		// The note the menu was on is the one picked, and the Delete key takes out what is picked.
		await rawCall(page, 'timeline track edit', { track: 'track0', notes: [{ at: 1, length: 1, pitch: 60, velocity: 0.3 }, { at: 3, length: 1, pitch: 64, velocity: 0.9 }] });
		await expect(note).toHaveCount(2);
		await note.nth(0).click({ button: 'right' });
		await expect(pickedMenu).toBeVisible();
		await page.keyboard.press('Escape');
		await expect(pickedMenu).toHaveCount(0);
		await page.keyboard.press('Delete');
		await expect.poll(async () => (await trackNamed(page, 'track0')).notes.map((n: any) => n.pitch)).toEqual([64]);
		// A click with no key takes the note out. One click on an empty cell puts a note on the
		// line of the grid before it, and the grid is the track's to choose.
		await note.first().click();
		await expect.poll(async () => (await trackNamed(page, 'track0')).notes.length).toBe(0);
		await choose(keys, 'Grid', '1 s');
		const boards = async (): Promise<any> => (await page.evaluate(() => (window as any).goofi.query.panels()[0].state)).keyboards ?? {};
		const track0 = (await trackNamed(page, 'track0')).id;
		await expect.poll(async () => (await boards())[track0]?.grid).toBe('1 s');
		await lane.click({ position: { x: ground.width * 0.3, y: ground.height * 0.5 } });
		await expect.poll(async () => (await trackNamed(page, 'track0')).notes.length).toBe(1);
		expect((await trackNamed(page, 'track0')).notes[0]).toMatchObject({ at: 2, length: 1 });
		// A drag along the ground makes a note in each cell it goes through, as one edit.
		await page.mouse.move(ground.x + ground.width * 0.5, ground.y + ground.height * 0.25);
		await page.mouse.down();
		await page.mouse.move(ground.x + ground.width * 0.9, ground.y + ground.height * 0.25, { steps: 12 });
		await expect.poll(async () => lane.locator('.note').count(), 'the notes show as they are made').toBeGreaterThan(2);
		await page.mouse.up();
		await expect.poll(async () => (await trackNamed(page, 'track0')).notes.length).toBeGreaterThan(2);
		const row = (await trackNamed(page, 'track0')).notes.slice(1);
		expect(new Set(row.map((n: any) => n.pitch)).size === 1 && new Set(row.map((n: any) => n.at)).size === row.length, 'one note a cell, along one pitch').toBe(true);
		await undo(page);
		await expect.poll(async () => (await trackNamed(page, 'track0')).notes.length, 'the drag is one step back').toBe(1);
		// A drag with Shift held draws a box that picks every note it touches: they move as one,
		// and the Delete key takes them all out.
		const ats = async (): Promise<number[]> => (await trackNamed(page, 'track0')).notes.map((n: any) => n.at);
		await rawCall(page, 'timeline track edit', { track: 'track0', notes: [{ at: 2, length: 1, pitch: 60, velocity: 0.8 }, { at: 4, length: 1, pitch: 64, velocity: 0.8 }] });
		await expect(note).toHaveCount(2);
		await page.keyboard.down('Shift');
		await page.mouse.move(ground.x + ground.width * 0.1, ground.y + 2);
		await page.mouse.down();
		await page.mouse.move(ground.x + ground.width * 0.8, ground.y + ground.height - 2, { steps: 6 });
		await expect(panel.getByTestId('timeline-box')).toBeVisible();
		await page.mouse.up();
		await page.keyboard.up('Shift');
		await expect(lane.locator('.note.picked')).toHaveCount(2);
		await dragBy(page, note.nth(0), ground.width * 0.125, 0);
		await expect.poll(ats).toEqual([3, 5]);
		await page.keyboard.press('Delete');
		await expect.poll(async () => (await trackNamed(page, 'track0')).notes.length).toBe(0);
		// The keys the keyboard shows are a bar beside it: an end dragged changes that end by whole
		// keys, and the keyboard shows as many.
		const keyRange = async (): Promise<number[]> => (await boards())[track0]?.range ?? [48, 72];
		const bar = (await keys.getByTestId('track-range-bar').boundingBox())!;
		await dragBy(page, keys.getByTestId('track-range-from'), 0, (bar.height * 12) / 128);
		await expect.poll(async () => (await keyRange())[1]).toBeLessThan(72);
		const [low, high] = await keyRange();
		expect(low).toBe(48);
		await expect(keys.getByTestId('track-keyboard').locator('span')).toHaveCount(high - low + 1);

		// A curve track is one line: a click on its lane makes a keyframe, and a drag moves it in
		// time and in value.
		const curve = fade;
		const attr = curve.getByTestId('track-lane');
		const box = (await attr.boundingBox())!;
		const keysOf = async (): Promise<any[]> => (await trackNamed(page, 'track1')).keys;
		await attr.click({ position: { x: box.width * 0.2, y: box.height * 0.75 } });
		await expect.poll(async () => (await keysOf()).length).toBe(1);
		await attr.click({ position: { x: box.width * 0.6, y: box.height * 0.25 } });
		await expect.poll(async () => (await keysOf()).length).toBe(2);
		const [first, last] = await keysOf();
		expect(first.at < last.at && first.value < last.value, 'the keyframes are where they were made').toBe(true);
		// A drag along the lane's ground makes a keyframe in each stretch it goes through, as one edit.
		await rawCall(page, 'timeline track edit', { track: 'track1', keys: [] });
		await expect(attr.locator('.key')).toHaveCount(0);
		await page.mouse.move(box.x + box.width * 0.1, box.y + box.height * 0.8);
		await page.mouse.down();
		await page.mouse.move(box.x + box.width * 0.3, box.y + box.height * 0.2, { steps: 10 });
		await expect.poll(async () => attr.locator('.key').count(), 'the keyframes show as they are made').toBeGreaterThan(2);
		await page.mouse.up();
		await expect.poll(async () => (await keysOf()).length).toBeGreaterThan(2);
		const painted = await keysOf();
		expect(painted.every((k, i) => i === 0 || (k.at > painted[i - 1].at && k.value > painted[i - 1].value)), 'they follow the drag').toBe(true);
		await undo(page);
		await expect.poll(async () => (await keysOf()).length, 'the drag is one step back').toBe(0);
		await rawCall(page, 'timeline track edit', { track: 'track1', keys: [first, last] });
		await expect(attr.locator('.key')).toHaveCount(2);
		await dragBy(page, attr.locator('.key').nth(1), box.width * 0.1, box.height * 0.2);
		await expect.poll(async () => (await keysOf())[1].value).toBeLessThan(last.value);
		expect((await keysOf())[1].at).toBeGreaterThan(last.at);
		await expectIntact(page, 'the timeline panel with a note track and a curve track');
	} finally {
		await resetPatch(page);
	}
});

test('the bar and the ruler steer the clock', async ({ page, hasTouch }) => {
	test.skip(hasTouch, 'the mouse walk; the finger has the test below');
	await openApp(page);
	try {
		// The walk begins with the clock at rest at 0, where the view begins, and at a tempo of 60:
		// the timeline counts beats, and a beat is then a second.
		await rawCall(page, 'clock set', { playing: false, time: 0 });
		await rawCall(page, 'variable entry edit', { name: 'clock.bpm', value: 60 });
		await rawCall(page, 'timeline track add', { kind: 'curve', name: 'track1' });
		await setPanelType(page, 'timeline');
		const panel = page.getByTestId('timeline-panel').first();
		const curve = panel.getByTestId('track-track1');
		await expect(curve).toBeVisible();

		// The bar steers the clock: a pause, a stop at 0, a position typed, a click on the ruler
		// and the tempo.
		await rawCall(page, 'clock set', { playing: true });
		await expect(panel.getByTestId('clock-play')).toHaveAccessibleName('Pause');
		await panel.getByTestId('clock-play').click();
		await expect(panel.getByTestId('clock-play')).toHaveAccessibleName('Play');
		await panel.getByTestId('clock-stop').click();
		// The position is a label in the corner beside the ruler, which a click makes a field.
		const time = panel.getByTestId('clock-time');
		await expect(time).toHaveText('0.0');
		const lastMark = async (): Promise<number> => Number(await panel.getByTestId('timeline-ruler').locator('.tick').last().innerText());
		await time.click();
		await panel.getByTestId('clock-time-input').fill('3');
		await panel.getByTestId('clock-time-input').press('Enter');
		await expect.poll(() => clock(page, 'time')).toBe(3);
		// A click half way along the ruler puts the position at the time the marks give that place.
		const ruler = panel.getByTestId('timeline-ruler').locator('.lane');
		const axis = (await ruler.boundingBox())!;
		const marks = await Promise.all([ruler.locator('.tick').first(), ruler.locator('.tick').last()].map(async (m) => ({ x: (await m.boundingBox())!.x, at: Number(await m.innerText()) })));
		const perSecond = (marks[1].x - marks[0].x) / (marks[1].at - marks[0].at);
		const timeAt = (share: number): number => marks[0].at + (axis.x + axis.width * share - marks[0].x) / perSecond;
		await ruler.click({ position: { x: axis.width / 2, y: 4 } });
		await expect.poll(() => clock(page, 'time')).toBeCloseTo(timeAt(0.5), 1);
		const bpm = panel.getByTestId('clock-bpm');
		await bpm.fill('90');
		await bpm.press('Enter');
		await expect.poll(() => clock(page, 'bpm')).toBe(90);
		await rawCall(page, 'variable entry edit', { name: 'clock.bpm', value: 60 });
		await expect.poll(() => clock(page, 'bpm')).toBe(60);
		// The section is the clock's own: `clock set` says what it is.
		const section = async (): Promise<[number, number] | null> => (await rawCall(page, 'clock set', {})).result.section;
		const span = async (): Promise<number> => {
			const now = await section();
			return now ? now[1] - now[0] : 0;
		};

		// A drag along the ruler marks the section the clock loops in.
		await page.mouse.move(axis.x + axis.width * 0.25, axis.y + 4);
		await page.mouse.down();
		await page.mouse.move(axis.x + axis.width * 0.5, axis.y + 4, { steps: 6 });
		await page.mouse.up();
		await expect.poll(span).toBeGreaterThan(0);
		expect(await span()).toBeCloseTo(timeAt(0.5) - timeAt(0.25), 1);
		const start = (await section())![0];
		expect(start).toBeCloseTo(timeAt(0.25), 1);
		await expect(panel.getByTestId('timeline-loop')).toBeVisible();
		// A click on the ruler outside the section clears it.
		await ruler.click({ position: { x: axis.width * 0.75, y: 4 } });
		await expect.poll(span).toBe(0);
		// A section that another client sets shows in the open panel, and goes when that client
		// clears it.
		await rawCall(page, 'clock set', { section: [start, start + 1] });
		await expect(panel.getByTestId('timeline-loop')).toBeVisible();
		await expect(panel.getByTestId('clock-loop')).toBeVisible();
		await rawCall(page, 'clock set', { section: [0, 0] });
		await expect(panel.getByTestId('timeline-loop')).toHaveCount(0);
		await expect(panel.getByTestId('clock-loop')).toHaveCount(0);

		// The range bar is the view: its end dragged in zooms in.
		const bar = (await panel.getByTestId('range-bar').boundingBox())!;
		const thumb = panel.getByTestId('range-bar').locator('.thumb');
		await dragBy(page, panel.getByTestId('range-to'), -bar.width / 2, 0);
		await expect.poll(lastMark).toBeLessThan(6);

		// A wheel turned along the axis over a lane moves the view: the thumb goes along the bar.
		const half = (await thumb.boundingBox())!;
		const under = (await curve.getByTestId('track-lane').boundingBox())!;
		await page.mouse.move(under.x + under.width / 2, under.y + under.height / 2);
		await page.mouse.wheel(axis.width / 4, 0);
		await expect.poll(async () => (await thumb.boundingBox())!.x).toBeGreaterThan(half.x + 1);

		// A track's edge dragged resizes the track in this panel, and changes nothing of the track.
		const tall = async (): Promise<number> => (await curve.locator('.lane').boundingBox())!.height;
		const [was, tracks] = [await tall(), JSON.stringify((await backendDoc(page)).timeline)];
		await dragBy(page, curve.getByTestId('track-grip'), 0, 40);
		await expect.poll(tall).toBeGreaterThan(was + 30);
		expect(JSON.stringify((await backendDoc(page)).timeline)).toBe(tracks);
	} finally {
		await resetPatch(page);
	}
});

test('what is picked is copied, and a paste holds the copy over the lanes until a press places it', async ({ page, hasTouch }) => {
	test.skip(hasTouch, 'the keys and the pointer that hovers are a desk\'s; the menu doors are walked here by a mouse');
	await openApp(page);
	try {
		await rawCall(page, 'clock set', { playing: false, time: 0 });
		await rawCall(page, 'variable entry edit', { name: 'clock.bpm', value: 60 });
		await rawCall(page, 'timeline track add', { kind: 'note', name: 'keys' });
		await rawCall(page, 'timeline track edit', { track: 'keys', notes: [{ at: 0, length: 1, pitch: 60, velocity: 0.8 }, { at: 1, length: 0.5, pitch: 64, velocity: 0.5 }] });
		await rawCall(page, 'timeline track add', { kind: 'curve', name: 'fade' });
		await rawCall(page, 'timeline track edit', { track: 'fade', keys: [{ at: 0.5, value: 0.2, curve: 'linear' }, { at: 1.5, value: 0.8, curve: 'step' }, { at: 4.5, value: 0.5, curve: 'linear' }] });
		await setPanelType(page, 'timeline');
		const panel = page.getByTestId('timeline-panel').first();
		const keys = panel.getByTestId('track-keys').getByTestId('track-lane');
		await expect(keys.locator('.note')).toHaveCount(2);
		const held = panel.getByTestId('timeline-placing');
		const ghosts = panel.getByTestId('track-placing');
		const notes = async (): Promise<number[][]> => (await trackNamed(page, 'keys')).notes.map((n: any) => [n.at, n.length, n.pitch, n.velocity]);
		// The view is 8 beats, and the keyboard the 25 keys from C3: a point of a note lane.
		const cell = async (beat: number, pitch: number): Promise<{ x: number; y: number }> => {
			const box = (await keys.boundingBox())!;
			return { x: box.x + (box.width * beat) / 8, y: box.y + box.height * (1 - (pitch - 48 + 0.5) / 25) };
		};

		// Ctrl+C copies the notes picked, and Ctrl+V takes the copy in hand: it is drawn where it
		// would land, its first cell under the pointer, and the track holds nothing of it yet.
		await keys.locator('.note').nth(0).click({ modifiers: ['ControlOrMeta'] });
		await keys.locator('.note').nth(1).click({ modifiers: ['ControlOrMeta'] });
		await expect(keys.locator('.note.picked')).toHaveCount(2);
		await page.keyboard.press('Control+c');
		let at = await cell(4.1, 62);
		await page.mouse.move(at.x, at.y);
		await page.keyboard.press('Control+v');
		await expect(held).toBeVisible();
		await expect(ghosts).toHaveCount(2);
		await expect(keys.locator('.note.picked'), 'a copy in hand picks none').toHaveCount(0);
		const first = (await ghosts.first().boundingBox())!;
		expect(Math.abs(first.x - (await cell(4, 62)).x), 'the copy begins on the line of the cell').toBeLessThan(3);
		// It follows the pointer, and Escape lets it go: nothing was placed.
		at = await cell(6.1, 50);
		await page.mouse.move(at.x, at.y);
		await expect.poll(async () => Math.abs((await ghosts.first().boundingBox())!.x - (await cell(6, 50)).x)).toBeLessThan(3);
		expect((await notes()).length).toBe(2);
		await page.keyboard.press('Escape');
		await expect(held).toHaveCount(0);
		await expect(ghosts).toHaveCount(0);
		// A press on the lane places it, as one edit: each note as far from the first as it was,
		// the lowest on the pointer's key, and the copies are what is picked.
		await page.keyboard.press('Control+v');
		at = await cell(4.1, 62);
		await page.mouse.move(at.x, at.y);
		await expect(ghosts).toHaveCount(2);
		await page.mouse.down();
		await page.mouse.up();
		await expect.poll(notes).toEqual([[0, 1, 60, 0.8], [1, 0.5, 64, 0.5], [4, 1, 62, 0.8], [5, 0.5, 66, 0.5]]);
		await expect(held).toHaveCount(0);
		await expect(ghosts).toHaveCount(0);
		await expect.poll(() => keys.locator('.note').evaluateAll((all) => all.flatMap((el, k) => (el.classList.contains('picked') ? [k] : [])))).toEqual([2, 3]);
		await undo(page);
		await expect.poll(async () => (await notes()).length, 'the paste is one step back').toBe(2);
	} finally {
		await resetPatch(page);
	}
});

test('a held finger opens a track\'s menu or a note\'s, and a tap makes a note and then takes it out', async ({ page, hasTouch }) => {
	test.skip(!hasTouch, 'the finger walk');
	await openApp(page);
	try {
		await setPanelType(page, 'timeline');
		await rawCall(page, 'clock set', { playing: false, time: 0 });
		await rawCall(page, 'timeline track add', { kind: 'note', name: 'keys' });
		const track = page.getByTestId('track-keys');
		const lane = (await track.getByTestId('track-lane').boundingBox())!;
		// Inside a cell, clear of the line it begins on and of the end a drag stretches: a tap
		// makes the note, and a tap on the note takes it out.
		const tap = (): Promise<void> => page.touchscreen.tap(lane.x + lane.width * 0.3, lane.y + lane.height * 0.505);
		for (const notes of [1, 0, 1]) {
			await tap();
			await expect.poll(async () => (await trackNamed(page, 'keys')).notes.length).toBe(notes);
		}
		// A finger held on the note opens the note's menu, where a mouse has its right click, and
		// neither moves the note nor takes it out: the menu has the note's settings.
		const finger = await touchSession(page);
		const [on, was] = [(await track.locator('.note').boundingBox())!, (await trackNamed(page, 'keys')).notes];
		await finger.down({ x: on.x + on.width / 2, y: on.y + on.height / 2 });
		await expect(page.getByTestId('picked-menu')).toBeVisible();
		await finger.up();
		await expect(page.locator('.context-menu'), 'the note\'s menu, and not the track\'s').toHaveCount(0);
		expect((await trackNamed(page, 'keys')).notes).toEqual(was);
		await expect(track.locator('.note.picked')).toHaveCount(1);
		// The menu copies the note it is on, and closes.
		await page.getByTestId('picked-copy').tap();
		await expect(page.getByTestId('picked-menu')).toHaveCount(0);
		const head = (await track.locator('.info').boundingBox())!;
		await finger.down({ x: head.x + head.width * 0.6, y: head.y + head.height / 2 });
		await expect(page.locator('.context-menu .item', { hasText: 'Hide Other Tracks' })).toBeVisible();
		await finger.up();
		await page.keyboard.press('Escape');
		await expect(page.locator('.context-menu')).toHaveCount(0);
		// Paste in the track's menu takes the copy in hand, and a tap on the lane places it there:
		// the phone runs its time down, so a tap below the note is later, and one right of it higher.
		await track.getByTestId('track-more').tap();
		await page.getByRole('menuitem', { name: 'Paste', exact: true }).tap();
		await expect(page.getByTestId('timeline-placing')).toBeVisible();
		await page.touchscreen.tap(lane.x + lane.width * 0.7, lane.y + lane.height * 0.705);
		await expect.poll(async () => (await trackNamed(page, 'keys')).notes.length).toBe(2);
		const [kept, copy] = (await trackNamed(page, 'keys')).notes;
		expect(kept).toEqual(was[0]);
		expect([copy.at > kept.at, copy.pitch > kept.pitch, copy.length], 'the copy is where the finger was').toEqual([true, true, kept.length]);
		await expect(page.getByTestId('timeline-placing')).toHaveCount(0);
		// Two keyframes closer than a finger is wide: a tap on the first one's dot picks that one,
		// not the one whose hit area reaches over it.
		await rawCall(page, 'timeline track add', { kind: 'curve', name: 'fade' });
		const near = [2, 2.2].map((at) => ({ at, value: 0.5, curve: 'linear' }));
		await rawCall(page, 'timeline track edit', { track: 'fade', keys: near });
		const fade = page.getByTestId('track-fade');
		const dots = fade.locator('.key');
		const [a, b] = [(await dots.nth(0).boundingBox())!, (await dots.nth(1).boundingBox())!];
		expect(Math.hypot(b.x - a.x, b.y - a.y), 'the dots are closer than half a hit area').toBeLessThan(22);
		await page.touchscreen.tap(a.x + a.width / 2, a.y + a.height / 2);
		await expect(dots.nth(0), 'the dot under the finger is the one picked').toHaveClass(/picked/);
		await expect(dots.nth(1)).not.toHaveClass(/picked/);
		// A finger held on a keyframe opens the menu of what is picked, as on a note.
		await finger.down({ x: a.x + a.width / 2, y: a.y + a.height / 2 });
		await expect(page.getByTestId('picked-menu').getByLabel('Value')).toBeVisible();
		await finger.up();
		// A keyframe's menu has the way to take it out: a tap on a keyframe picks it.
		await page.getByTestId('picked-delete').tap();
		await expect.poll(async () => (await trackNamed(page, 'fade')).keys.length).toBe(1);
		await expect(page.getByTestId('picked-menu')).toHaveCount(0);
		await expectIntact(page, 'the timeline panel on a phone');
	} finally {
		await resetPatch(page);
	}
});

test('a curve track records its input into itself', async ({ page }) => {
	await openApp(page);
	try {
		await rawCall(page, 'clock set', { playing: false, time: 0 });
		await setPanelType(page, 'timeline');
		await rawCall(page, 'variable entry add', { name: 'desk.level', value: 0 });
		await rawCall(page, 'timeline track add', { kind: 'curve', name: 'take' });
		const take = page.getByTestId('track-take');
		const record = (track: Locator): Promise<Locator> => settings(track, '[data-testid="track-record"]');
		// The input is an expression, as a param's.
		await rawCall(page, 'timeline track edit', { track: 'take', input: 'vars.desk.level' });
		// The button begins the recording, lit while it runs, and the paused clock plays for it.
		await (await record(take)).click();
		await expect(await record(take)).toHaveAttribute('aria-pressed', 'true');
		await expect.poll(() => clock(page, 'playing')).toBe(1);
		await rawCall(page, 'variable entry edit', { name: 'desk.level', value: 5 });
		// What the recording takes shows in the lane while it runs: a line through its samples so far.
		await expect(take.getByTestId('track-taking')).toHaveAttribute('d', /^M.+L/);
		// The button again ends it: the keyframes follow what the input held, and the range holds it.
		await (await record(take)).click();
		await expect(await record(take)).toHaveAttribute('aria-pressed', 'false');
		await expect.poll(async () => (await trackNamed(page, 'take')).keys.at(-1)?.value).toBe(5);
		await expect(take.getByTestId('track-taking'), 'the take is the track\'s now').toHaveAttribute('d', '');
	} finally {
		await resetPatch(page);
	}
});
