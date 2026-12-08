import { test, expect, type Locator, type Page } from '@playwright/test';
import { openApp, resetPatch } from '../lib/app';
import { addLink, addReadyNode, frameSummary, updateParam } from '../lib/goofi';
import { rawCall } from '../lib/raw';

type Clip = { x: number; y: number; width: number; height: number };

/** A page region's red-channel contrast, its strongest blue-over-red tint (the series colour is
 * blue, the labels and the chrome are grey) and the share of rows carrying that tint. */
async function inspect(page: Page, clip: Clip): Promise<{ contrast: number; tint: number; litRows: number }> {
	const png = (await page.screenshot({ clip })).toString('base64');
	return page.evaluate(async (encoded) => {
		const bytes = Uint8Array.from(atob(encoded), (c) => c.charCodeAt(0));
		const bitmap = await createImageBitmap(new Blob([bytes], { type: 'image/png' }));
		const canvas = new OffscreenCanvas(bitmap.width, bitmap.height);
		const ctx = canvas.getContext('2d')!;
		ctx.drawImage(bitmap, 0, 0);
		const { data, width, height } = ctx.getImageData(0, 0, bitmap.width, bitmap.height);
		bitmap.close();
		let low = 255;
		let high = 0;
		let tint = 0;
		let litRows = 0;
		for (let y = 0; y < height; y++) {
			let lit = false;
			for (let x = 0; x < width; x++) {
				const i = (y * width + x) * 4;
				const r = data[i];
				const blue = data[i + 2] - r;
				low = Math.min(low, r);
				high = Math.max(high, r);
				tint = Math.max(tint, blue);
				if (blue > 30) lit = true;
			}
			if (lit) litRows++;
		}
		return { contrast: high - low, tint, litRows: litRows / height };
	}, png);
}

test('the plot surface draws a viewer inside its card, and only while the card shows it', async ({ page }) => {
	// The editor's viewers draw on ONE canvas under the cards. Only pixels can say that a signal
	// arrives as a picture, a collapsed body leaves none behind, and the picture pans with its card.
	const glErrors: string[] = [];
	page.on('console', (m) => {
		if (m.text().includes('INVALID_OPERATION')) glErrors.push(m.text());
	});
	await page.setViewportSize({ width: 1280, height: 800 });
	await openApp(page);
	try {
		const osc = await addReadyNode(page, 'LFO', [120, 80]);
		await updateParam(page, osc, 'lfo', 'mode', 'block');
		await updateParam(page, osc, 'lfo', 'sfreq', 64);
		const card = page.locator(`.svelte-flow__node[data-id="${osc}"]`);
		const body = card.locator('.slot-viewer .body');
		let ramp = '';

		await test.step('a sine arrives decoded and draws a band that is not flat', async () => {
			await expect
				.poll(async () => {
					const s = await frameSummary(page, osc);
					return s?.numeric ? { dtype: s.dtype, spans: s.numeric.max - s.numeric.min > 0 } : null;
				}, { message: 'an f32 frame with a span reached the tab' })
				.toEqual({ dtype: '<f4', spans: true });
			await expect
				.poll(async () => (await inspect(page, (await body.boundingBox())!)).tint)
				.toBeGreaterThan(40);
			await expect
				.poll(async () => (await inspect(page, (await body.boundingBox())!)).litRows, { message: 'the line sweeps the body, not one row of it' })
				.toBeGreaterThan(0.4);
		});
		// The pane's grid dots are the texture "nothing painted" is judged against.
		// Read after the plot drew, so the dots are on the page, and below the card as it now stands.
		const drawn = (await card.boundingBox())!;
		const bare = { x: drawn.x, y: drawn.y + drawn.height + 40, width: drawn.width, height: 60 };
		const flatPane = (await inspect(page, bare)).contrast + 10;

		await test.step('a collapsed viewer draws nothing in its rect', async () => {
			const was = (await body.boundingBox())!;
			await card.getByLabel('toggle viewer').first().click();
			await expect(body).toHaveCount(0);
			const now = (await card.boundingBox())!;
			const top = Math.max(was.y, now.y + now.height + 2);
			const below = { x: was.x, y: top, width: was.width, height: was.y + was.height - top };
			expect(below.height, 'the card shrank away from where the plot was').toBeGreaterThan(20);
			await expect
				.poll(async () => (await inspect(page, below)).contrast, { message: 'the freed room is flat pane' })
				.toBeLessThan(flatPane);
			await card.getByLabel('toggle viewer').first().click();
			await expect(body).toBeVisible();
		});

		await test.step('a pan keeps the plot inside its card', async () => {
			await expect
				.poll(async () => (await inspect(page, (await body.boundingBox())!)).tint)
				.toBeGreaterThan(40);
			const pane = (await page.locator('.svelte-flow__pane').boundingBox())!;
			const before = (await card.boundingBox())!;
			const from = { x: pane.x + pane.width - 80, y: pane.y + pane.height - 80 };
			await page.mouse.move(from.x, from.y);
			await page.mouse.down();
			await page.mouse.move(from.x + 60, from.y + 40, { steps: 4 });
			await page.mouse.move(from.x + 120, from.y + 80, { steps: 4 });
			await page.mouse.up();
			await expect.poll(async () => (await card.boundingBox())!.x - before.x, { message: 'the card moved with the pan' })
				.toBeGreaterThan(100);
			const box = (await body.boundingBox())!;
			const cardBox = (await card.boundingBox())!;
			await expect
				.poll(async () => (await inspect(page, box)).tint, { message: 'the plot moved with the card' })
				.toBeGreaterThan(40);
			const above = { x: cardBox.x + 20, y: cardBox.y - 30, width: cardBox.width - 40, height: 20 };
			const right = { x: cardBox.x + cardBox.width + 16, y: box.y, width: 24, height: box.height };
			await expect.poll(async () => (await inspect(page, above)).contrast, { message: 'nothing painted above the card' }).toBeLessThan(flatPane);
			await expect.poll(async () => (await inspect(page, right)).contrast, { message: 'nothing painted beside the card' }).toBeLessThan(flatPane);
		});

		await test.step('four docked viewers beside the editor leave the card its plot, and it still pans', async () => {
			// A worker may hold four WebGL contexts, and the editor with four panels is five surfaces:
			// one shared context draws them all, or the editor's, the oldest, is the one lost.
			const editor = await page.evaluate(() => (window as any).goofi.query.panels()[0].panelId as string);
			const docked: string[] = [];
			for (let i = 0; i < 4; i++) {
				const born = await rawCall(page, 'layout panel add', { beside: editor, side: 'left', ratio: 0.12 });
				expect(born.error).toBeUndefined();
				docked.push(born.result.id);
				const state = { node: osc, slot: 'out', kind: 'line' };
				const edited = await rawCall(page, 'layout panel edit', { panel: born.result.id, type: 'viewer', state });
				expect(edited.error).toBeUndefined();
			}
			const bodies = page.locator('.vp-body');
			for (let i = 0; i < 4; i++)
				await expect.poll(async () => (await inspect(page, (await bodies.nth(i).boundingBox())!)).tint).toBeGreaterThan(40);
			await expect
				.poll(async () => (await inspect(page, (await body.boundingBox())!)).tint, { message: 'the card keeps its plot' })
				.toBeGreaterThan(40);
			const pane = (await page.locator('.svelte-flow__pane').boundingBox())!;
			const before = (await card.boundingBox())!;
			const from = { x: pane.x + pane.width - 80, y: pane.y + pane.height - 80 };
			await page.mouse.move(from.x, from.y);
			await page.mouse.down();
			await page.mouse.move(from.x - 60, from.y - 40, { steps: 4 });
			await page.mouse.move(from.x - 120, from.y - 80, { steps: 4 });
			await page.mouse.up();
			await expect.poll(async () => before.x - (await card.boundingBox())!.x, { message: 'the card moved with the pan' })
				.toBeGreaterThan(100);
			await expect
				.poll(async () => (await inspect(page, (await body.boundingBox())!)).tint, { message: 'the plot moved with the card' })
				.toBeGreaterThan(40);
			for (const id of docked) expect((await rawCall(page, 'layout remove', { entry: id })).error).toBeUndefined();
			await expect(bodies).toHaveCount(0);
		});

		await test.step('an image draws beside a line plot, with no GL error', async () => {
			ramp = await addReadyNode(page, 'graphics:Gradient', [520, 80]);
			const image = page.locator(`.svelte-flow__node[data-id="${ramp}"] .slot-viewer .body`);
			await expect
				.poll(async () => (await inspect(page, (await image.boundingBox())!)).contrast)
				.toBeGreaterThan(100);
			expect(glErrors).toEqual([]);
		});

		await test.step('a hover near the line reads the point under it, and nothing away from it', async () => {
			// A constant under a fixed range draws one line that never moves, across the middle.
			const still = await addReadyNode(page, 'signal:Constant', [120, 460]);
			await updateParam(page, still, 'constant', 'shape', '64');
			const viewer = [{ slot: 'out', kind: 'line', settings: { yAuto: false, yMin: -1, yMax: 1 } }];
			expect((await rawCall(page, 'node edit', { node: still, viewer })).error).toBeUndefined();
			await expect.poll(async () => (await frameSummary(page, still))?.shape?.[0] ?? 0).toBe(64);
			const line = page.locator(`.svelte-flow__node[data-id="${still}"] .slot-viewer .body`);
			const box = (await line.locator('.viewer-feed').boundingBox())!;
			await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
			// The readout is portalled to <body>: the value over the sample index.
			const readout = page.locator('.viewer-hover-readout');
			await expect(readout).toHaveText(/^-?\d[\d.]*\s*x \d+$/);
			await expect(line.locator('.mark')).toHaveCount(1);
			await page.mouse.move(4, 4);
			await expect(readout).toHaveCount(0);
		});

		await test.step('a hover over an image reads the pixel coordinate and its value', async () => {
			const image = page.locator(`.svelte-flow__node[data-id="${ramp}"] .slot-viewer .body`);
			const box = (await image.boundingBox())!;
			await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
			await expect(page.locator('.viewer-hover-readout')).toHaveText(/^-?[\d.]+x \d+y \d+$/);
			await expect(image.locator('.mark')).toHaveCount(0);
		});
	} finally {
		await resetPatch(page);
	}
});

/** A viewer body's size on screen, in device pixels: what a frame for it can show at most. */
async function devicePx(page: Page, feed: Locator): Promise<{ w: number; h: number }> {
	const box = (await feed.boundingBox())!;
	const dpr = await page.evaluate(() => window.devicePixelRatio);
	return { w: box.width * dpr, h: box.height * dpr };
}

/** The shape the page's stream of a slot carries. */
async function wire(page: Page, uid: string): Promise<number[]> {
	return (await frameSummary(page, uid))?.wire ?? [];
}

/** A demand moves in 32-px steps, so a wire axis is within one step of the pixels it is drawn on. */
const STEP = 32;

/** Poll until the 1-D stream of `uid` is as long as `feed` is wide on screen, in device pixels. */
async function expectWidth(page: Page, uid: string, feed: Locator, message: string): Promise<void> {
	await expect
		.poll(
			async () => {
				const [n] = await wire(page, uid);
				const { w } = await devicePx(page, feed);
				return n >= w - STEP && n <= w + STEP ? 'fits' : `${n} samples for ${w} px`;
			},
			{ message }
		)
		.toBe('fits');
}

/** Poll until the picture of `uid` fits the box of `feed` in device pixels and fills one side. */
async function expectBox(page: Page, uid: string, feed: Locator, message: string): Promise<void> {
	await expect
		.poll(
			async () => {
				const [h, w] = await wire(page, uid);
				const [srcH, srcW] = (await frameSummary(page, uid))?.shape ?? [];
				const px = await devicePx(page, feed);
				const inside = w <= px.w + STEP && h <= px.h + STEP;
				// A source smaller than the box is sent whole; a larger one reaches the box on one side.
				const fills = (w === srcW && h === srcH) || w >= px.w - STEP || h >= px.h - STEP;
				return inside && fills ? 'fits' : `${w}x${h} texels of ${srcW}x${srcH} for ${px.w}x${px.h} px`;
			},
			{ message }
		)
		.toBe('fits');
}

test.describe('on a dense display', () => {
	test.use({ deviceScaleFactor: 2 });
	test('a stream carries two samples a CSS pixel', async ({ page }) => {
		await page.setViewportSize({ width: 1280, height: 800 });
		await openApp(page);
		try {
			// 20000 samples a frame and a picture: more than any viewer here has pixels for.
			const osc = await addReadyNode(page, 'LFO', [80, 60]);
			const buf = await addReadyNode(page, 'Buffer', [80, 320]);
			const ramp = await addReadyNode(page, 'graphics:Gradient', [420, 60]);
			await updateParam(page, osc, 'lfo', 'mode', 'block');
			await updateParam(page, osc, 'lfo', 'sfreq', 10000);
			await addLink(page, osc, 'out', buf, 'input');
			const feedOf = (uid: string) => page.locator(`.svelte-flow__node[data-id="${uid}"] .viewer-feed`);
			const line = feedOf(buf);
			const picture = feedOf(ramp);
			await expect.poll(async () => (await frameSummary(page, buf))?.shape?.[0] ?? 0, { message: 'the buffer fills' }).toBeGreaterThan(8000);

			await test.step('a card is sent its own pixels, the line as samples and the picture as a box', async () => {
				await expectWidth(page, buf, line, 'the line carries a sample a device pixel');
				await expectBox(page, ramp, picture, 'the picture fits its card');
			});

			await test.step('a zoom into the canvas is followed, and so is the zoom back out', async () => {
				const before = (await line.boundingBox())!;
				const samples = (await wire(page, buf))[0];
				await page.mouse.move(before.x + 4, before.y + 4);
				await page.mouse.wheel(0, -600);
				await expect.poll(async () => (await line.boundingBox())!.width / before.width).toBeGreaterThan(1.5);
				await expectWidth(page, buf, line, 'the zoomed card is sent more');
				await expect.poll(async () => (await wire(page, buf))[0]).toBeGreaterThan(samples);
				await page.mouse.wheel(0, 600);
				await expect.poll(async () => Math.abs((await line.boundingBox())!.width - before.width)).toBeLessThan(4);
				await expectWidth(page, buf, line, 'and less again at the old zoom');
			});
		} finally {
			await resetPatch(page);
		}
	});
});

test('the brain draws a scalp on the surface, and its 3-D mode owns the drag', async ({ page }) => {
	// A value per named channel is a topomap; in 3-D a press on the brain must not start a node drag.
	await page.setViewportSize({ width: 1280, height: 800 });
	await openApp(page);
	try {
		const c = await addReadyNode(page, 'signal:Constant', [160, 120]);
		await updateParam(page, c, 'constant', 'shape', '4');
		const m = await addReadyNode(page, 'signal:Meta', [420, 120]);
		await updateParam(page, m, 'meta', 'labels', 'Fz,Cz,Pz,Oz');
		await addLink(page, c, 'out', m, 'input');
		await expect.poll(() => frameSummary(page, m)).not.toBeNull();
		const card = page.locator(`.svelte-flow__node[data-id="${m}"]`);
		const feed = card.locator('.slot-viewer .body .viewer-feed');

		await test.step('a value per channel draws a scalp map', async () => {
			await rawCall(page, 'node edit', { node: m, viewer: [{ slot: 'out', kind: 'brain', settings: {} }] });
			await expect
				.poll(async () => (await inspect(page, (await feed.boundingBox())!)).contrast, { message: 'the head disc is painted' })
				.toBeGreaterThan(60);
		});

		await test.step('the 3-D brain takes the drag', async () => {
			await updateParam(page, c, 'constant', 'shape', '4,4');
			await rawCall(page, 'node edit', { node: m, viewer: [{ slot: 'out', kind: 'brain', settings: { mode: '3d' } }] });
			await expect(feed, 'the viewer declares its drag once the frame is drawn').toHaveClass(/nodrag/);
			const before = (await card.boundingBox())!;
			const box = (await feed.boundingBox())!;
			await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
			await page.mouse.down();
			await page.mouse.move(box.x + box.width / 2 + 60, box.y + box.height / 2 + 40, { steps: 8 });
			await page.mouse.up();
			const after = (await card.boundingBox())!;
			expect({ dx: after.x - before.x, dy: after.y - before.y }, 'the press moved no node').toEqual({ dx: 0, dy: 0 });
		});
	} finally {
		await resetPatch(page);
	}
});
