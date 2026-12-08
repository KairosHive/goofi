import { test, expect, type Page } from '@playwright/test';
import { closeSplit, resetPatch, setPanelType, splitRight, openApp } from '../lib/app';
import { rawCall } from '../lib/raw';

/**
 * The agent panel, driven end to end against a real PTY. The harness is `_sh`, a plain `sh` that
 * `globalSetup` writes into the scoped `GOOFI_HOME`, spawned over a raw `/control` socket because
 * the launcher lists no `_` entry. The markers are spelled `goofi''markN`: only the child prints
 * them joined, so no assertion passes on the echo of the input.
 */

const spawnSh = async (page: Page): Promise<string> =>
	(await rawCall(page, 'agent start', { name: '_sh' })).result.instance_id;

/** An instance's state on the manager's roster, or 'gone' once it has been dismissed. */
async function stateOf(page: Page, id: string): Promise<string> {
	const roster = (await rawCall(page, 'agent list', {})).result;
	return roster.instances.find((i: { id: string }) => i.id === id)?.state ?? 'gone';
}

/** Make the last panel an agent panel and wait for it to attach. A fresh agent panel claims a
 * running instance no other panel is showing — which is what makes closing and reopening one a
 * re-attach rather than a relaunch. Before any instance exists, the panel shows its launcher
 * instead: `shows` names the test id to wait for. */
async function openAgentPanel(page: Page, shows: 'agent-terminal' | 'agent-launcher' = 'agent-terminal'): Promise<void> {
	await setPanelType(page, 'agent', { last: true });
	await expect(page.getByTestId(shows)).toBeVisible();
}

/** Type a line into the terminal and wait for the CHILD's answer to it. */
async function say(page: Page, marker: string): Promise<void> {
	await page.getByTestId('agent-terminal').click();
	await page.keyboard.type(`echo goofi''${marker}`);
	await page.keyboard.press('Enter');
	await expect(page.getByTestId('agent-terminal')).toContainText(`goofi${marker}`);
}

/** Stop and then DISMISS an instance, leaving nothing on the roster for the next spec. The second
 * stop is what dismisses, and only an ALREADY-EXITED instance is dismissed by one — so it waits
 * for the exit first. Then wait for the CLIENT to agree: a panel still bound to it would keep a ✕
 * that asks instead of closing, which is how this raced the first time. */
async function sweep(page: Page, id: string): Promise<void> {
	await rawCall(page, 'agent stop', { instance: id });
	await expect.poll(() => stateOf(page, id)).toMatch(/exited|gone/);
	if ((await stateOf(page, id)) === 'exited') await rawCall(page, 'agent stop', { instance: id });
	await expect.poll(() => stateOf(page, id)).toBe('gone');
	await expect(page.getByTestId('agent-launcher')).toBeVisible();
}

/** Hand the shared backend back, from a `finally`. Its OWN failure must not replace the failure
 * that sent us here — masking one cost two rounds of debugging the wrong thing — but a run whose
 * body passed still fails on a leak, which is what the contract in `lib/app.ts` is for. */
async function handBack(page: Page, id: string, threw: boolean): Promise<void> {
	try {
		if (id) await sweep(page, id);
		await closeSplit(page);
		await resetPatch(page);
	} catch (e) {
		if (!threw) throw e;
		console.error('agent-panel: cleanup after a failed body', e);
	}
}

test('a harness runs in a panel, and its transcript survives closing that panel', async ({
	page
}) => {
	await openApp(page);
	let id = '';
	let threw = true;
	try {
		await splitRight(page);
		await openAgentPanel(page, 'agent-launcher');

		id = await spawnSh(page);
		await expect(page.getByTestId('agent-terminal')).toBeVisible();
		await say(page, 'mark42');

		// Push the marker OUT of the server's 8 KB replay tail, so the reopened panel below can
		// only show it through a Terminal that outlived the panel.
		await page.getByTestId('agent-terminal').click();
		await page.keyboard.type(
			"i=0; while [ $i -lt 300 ]; do i=$((i+1)); echo XXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXX; done; echo goofi''burstend"
		);
		await page.keyboard.press('Enter');
		await expect(page.getByTestId('agent-terminal')).toContainText('goofiburstend');

		// Close the VIEW: the ✕ asks rather than killing, and Detach leaves the agent running.
		await page.getByTestId('panel-header').nth(1).getByRole('button', { name: 'Close panel' }).click();
		await expect(page.getByTestId('agent-close-dialog')).toBeVisible();
		await page.getByTestId('agent-detach').click();
		await expect(page.locator('.panel')).toHaveCount(1);
		expect(await stateOf(page, id), 'a detach killed the harness').toBe('running');

		// Reopening finds the transcript. The marker is beyond the server's replay tail, so only
		// the Terminal that outlived the panel holds it, in scrollback, which Shift+PageUp reaches.
		await splitRight(page);
		await openAgentPanel(page);
		await expect(page.getByTestId('agent-terminal')).toContainText('goofiburstend');
		await page.getByTestId('agent-terminal').click();
		// The marker is about 300 lines up. Sixty pages reach the top on a grid of seven rows or more.
		for (let i = 0; i < 60; i++) await page.keyboard.press('Shift+PageUp');
		await expect(page.getByTestId('agent-terminal')).toContainText('goofimark42');

		// The TopBar chip is the door from outside the panel: it lists what is running, and choosing
		// one raises the same question — this time answered with Kill.
		await page.getByTestId('topbar-agents').click();
		await page.locator('.context-menu .item').first().click();
		await expect(page.getByTestId('agent-close-dialog')).toBeVisible();
		await page.getByTestId('agent-kill').click();
		// `gone`, not `exited`: a dead harness is dropped rather than kept, and the app asks the
		// manager to drop it as soon as it sees the exit.
		await expect.poll(() => stateOf(page, id)).toBe('gone');
		threw = false;
	} finally {
		await handBack(page, id, threw);
	}
});

test('a harness that dies hands its panel back to the launcher, and says why', async ({ page }) => {
	await openApp(page);
	let id = '';
	let threw = true;
	try {
		await splitRight(page);
		await openAgentPanel(page, 'agent-launcher');
		id = await spawnSh(page);
		await expect(page.getByTestId('agent-terminal')).toBeVisible();

		// A crash: nobody asked this child to stop and it did not end well.
		await page.getByTestId('agent-terminal').click();
		await page.keyboard.type('exit 7');
		await page.keyboard.press('Enter');

		// No frozen last screen and no dismiss button to press — the panel offers a new harness.
		await expect(page.getByTestId('agent-launcher')).toBeVisible();
		await expect(page.getByTestId('toast')).toContainText('exited unexpectedly');
		// …and nothing dead is left behind on the manager's roster either.
		await expect.poll(() => stateOf(page, id)).toBe('gone');
		id = '';
		threw = false;
	} finally {
		await handBack(page, id, threw);
	}
});
