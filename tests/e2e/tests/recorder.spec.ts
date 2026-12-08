import { test, expect } from '@playwright/test';
import { openApp, splitRight, setPanelType } from '../lib/app';
import { addNode, addReadyNode, undo } from '../lib/goofi';
import { armSocketControl, dropSocket, restoreSocket, backendDoc, rawCall } from '../lib/raw';

test('recorder selects outputs and stores row quality', async ({ page }) => {
	await openApp(page);
	// A press beside an open menu closes it and does nothing else: it lands on the layer under it.
	const away = () => page.locator('.ui-catcher').last().click();
	try {
		const multi = await addNode(page, 'signal:Quantize', [30, 60]);
		const video = await addReadyNode(page, 'graphics:Constant', [300, 60]);
		const doc = await backendDoc(page);
		await splitRight(page);
		await setPanelType(page, 'recorder', { last: true });
		const panel = page.getByTestId('recorder-panel');
		await expect(panel).toBeVisible();
		const rows = panel.getByTestId('recorder-stream');
		const index = page.getByRole('menuitemcheckbox', { name: 'index', exact: true });
		await panel.getByTestId('recorder-add-node').click();
		await page.getByRole('menuitem', { name: doc.nodes[multi].name, exact: true }).click();
		await expect(page.getByRole('menuitemcheckbox', { name: 'out', exact: true })).toHaveAttribute('aria-checked', 'true');
		await expect(index).toHaveAttribute('aria-checked', 'true');
		await index.click();
		await expect(index).toHaveAttribute('aria-checked', 'false');
		await expect(rows).toHaveCount(0);
		await away();
		await expect(rows).toHaveCount(1);
		await expect(rows.first()).toHaveAttribute('data-output', `${multi}/out`);
		// The drop below starts from a node with nothing armed.
		await undo(page);
		await expect(rows).toHaveCount(0);

		const header = page.locator(`.svelte-flow__node[data-id="${multi}"] .header`);
		const from = (await header.boundingBox())!;
		const to = (await panel.boundingBox())!;
		await page.mouse.move(from.x + from.width / 2, from.y + from.height / 2);
		await page.mouse.down();
		await page.mouse.move(to.x + to.width / 2, to.y + to.height / 2, { steps: 20 });
		await page.mouse.up();
		await expect(index).toHaveAttribute('aria-checked', 'true');
		await away();
		await expect(rows).toHaveCount(2);

		await panel.getByTestId('recorder-add-node').click();
		await page.getByRole('menuitem', { name: doc.nodes[video].name, exact: true }).click();
		await expect(rows).toHaveCount(3);
		const quality = panel.locator(`[data-testid="recorder-stream"][data-output="${video}/out"]`)
			.getByLabel('Quality', { exact: true });
		await expect(quality).toHaveValue('high');
		await quality.selectOption('very_high');
		await expect(quality).toHaveValue('very_high');
		expect((await backendDoc(page)).nodes[video].record).toEqual([{ slot: 'out', quality: 'very_high' }]);
	} finally {
		await rawCall(page, 'session new');
	}
});

test('recorder refreshes after patch load and reconnect', async ({ page }, testInfo) => {
	await armSocketControl(page);
	await openApp(page);
	const node = await addNode(page, 'signal:Quantize', [30, 60]);
	const lfo = await addReadyNode(page, 'LFO', [30, 260]);
	for (const output of [`${node}/out`, `${lfo}/out`]) await rawCall(page, 'record arm', { output });
	await setPanelType(page, 'recorder');
	const toggle = page.getByTestId('recorder-toggle');
	const root = testInfo.outputPath('recordings');
	const path = testInfo.outputPath('recording.gfi');
	try {
		expect((await rawCall(page, 'record start', { root })).error).toBeUndefined();
		await expect(toggle).toHaveText('Stop');
		expect((await rawCall(page, 'session save', { path })).error).toBeUndefined();
		expect((await rawCall(page, 'session load', { path })).error).toBeUndefined();
		await expect(toggle).toHaveText('Start');
		expect((await rawCall(page, 'record status')).result.running).toBe(false);
		expect((await rawCall(page, 'record start', { root })).error).toBeUndefined();
		await expect(toggle).toHaveText('Stop');
		await dropSocket(page);
		// A separate client stops the recording while this tab cannot receive events.
		const peer = await page.context().newPage();
		await peer.goto('/');
		expect((await rawCall(peer, 'record stop')).error).toBeUndefined();
		await peer.close();
		await restoreSocket(page);
		await expect(toggle).toHaveText('Start');
	} finally {
		await restoreSocket(page);
		await rawCall(page, 'session new');
	}
});
