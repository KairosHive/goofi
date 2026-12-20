// The share, in two real browsers: the host opens the guest door from its top bar and makes an
// invite link; a guest in a separate context (its own cookies, as a friend's browser would be)
// opens the link, edits the patch within its role, and is sent away. The tunnel is off: what
// crosses the internet is `goofi-tests`' and the field test's business, and the door is the same.

import { test, expect, type Page } from '@playwright/test';
import { appReady, openApp, restorePanelType, setPanelType } from '../lib/app';
import { addReadyNode, nodes, selectNode } from '../lib/goofi';
import { rawCall } from '../lib/raw';

/** The share panel, opened from the host's top bar. */
async function sharePanel(page: Page) {
	const panel = page.getByTestId('share-panel');
	if (!(await panel.isVisible())) await page.getByTestId('topbar-share').click();
	await expect(panel).toBeVisible();
	return panel;
}

/** Follow an invite as a friend would: the link's page asks, and the button lets them in. A
 * preview of the link (a chat app's card) reads that page and spends nothing. */
async function joinAs(guest: Page, link: string): Promise<void> {
	await guest.goto(link);
	await guest.getByRole('button', { name: 'Join' }).click();
	await appReady(guest);
	// A guest is sent none of the host's plugins, and is told of no failure for it.
	await expect(guest.getByTestId('toast').filter({ hasText: 'Plugin' })).toHaveCount(0);
}

/** Close the share panel with the key a person would press. */
async function closePanel(page: Page): Promise<void> {
	await page.keyboard.press('Escape');
	await expect(page.getByTestId('share-panel')).toBeHidden();
}

test.describe('sharing a patch', () => {
	test('a host shares, an editor joins and edits within its role, and is sent away', async ({ page, browser }) => {
		await openApp(page);
		// A share a spec left open must not leak into this one, nor this one's into the next.
		await rawCall(page, 'share stop');
		const guestContext = await browser.newContext();
		try {
			// The host opens the door, on this computer only.
			let panel = await sharePanel(page);
			const tunnel = panel.getByTestId('share-tunnel').locator('input');
			if (await tunnel.isChecked()) await tunnel.uncheck();
			await panel.getByTestId('share-start').click();
			await expect(panel.getByTestId('share-status')).toContainText('This computer only');

			// An editor link, with what an editor can and cannot do said beside it.
			await panel.getByTestId('share-role-editor').click();
			await expect(panel.getByTestId('share-role-says')).toContainText('Writes no code');
			await panel.getByTestId('share-invite').click();
			const link = await panel.getByTestId('share-link').inputValue();
			expect(link).toMatch(/^http:\/\/127\.0\.0\.1:\d+\/join\?k=/);
			await closePanel(page);

			// The guest opens the link in a browser of its own: the app, as a guest.
			const guest = await guestContext.newPage();
			await joinAs(guest, link);
			await expect(guest.getByTestId('topbar-share'), 'a guest is never offered the share').toHaveCount(0);
			await expect(guest.getByTestId('topbar-save'), 'nor saving to the host’s disk').toHaveCount(0);
			await expect(guest.getByTestId('topbar-load')).toHaveCount(0);

			// The host's roster names the guest, live.
			panel = await sharePanel(page);
			await expect(panel.getByTestId('share-guests')).toContainText('Guest');
			await expect(panel.getByTestId('share-guests')).toContainText('editor');
			await closePanel(page);

			// The host's edit reaches the guest; the guest's edit reaches the host.
			const hostNode = await addReadyNode(page, 'LFO');
			await expect.poll(async () => (await nodes(guest)).map((n) => n.uid)).toContain(hostNode);
			const guestNode = await addReadyNode(guest, 'signal:Constant');
			await expect.poll(async () => (await nodes(page)).map((n) => n.uid)).toContain(guestNode);

			// What reaches the host's machine is refused, from the guest's own raw socket too.
			const listed = await rawCall(guest, 'dir list', { path: '/' });
			expect(listed.error).toContain("host's alone");
			const saved = await rawCall(guest, 'session save', { path: '/tmp/x.gfi' });
			expect(saved.error).toContain("host's alone");

			// Sent away: the guest's page says it was cut, and its cookie no longer opens anything.
			panel = await sharePanel(page);
			const row = panel.locator('[data-testid^="share-guest-"]').first();
			const id = (await row.getAttribute('data-testid'))!.replace('share-guest-', '');
			await panel.getByTestId(`share-kick-${id}`).click();
			await expect(panel.getByTestId('share-guests')).toHaveCount(0);
			await expect(guest.getByTestId('topbar-connection')).toContainText('disconnected');
			const after = await guest.request.get(new URL('/', link).toString());
			expect(after.status()).toBe(401);

			// The door closes, and the panel offers to open it again.
			await panel.getByTestId('share-stop').click();
			await expect(panel.getByTestId('share-start')).toBeVisible();
			await closePanel(page);
		} finally {
			await guestContext.close();
			await rawCall(page, 'share stop');
		}
	});

	test('what an editor writes is shown to the host as text, never run', async ({ page, browser }) => {
		// Whatever the policy blocks is reported here: the app itself must never need it.
		await page.addInitScript(() => {
			(window as any).__violations = [];
			document.addEventListener('securitypolicyviolation', (e) => (window as any).__violations.push(`${e.violatedDirective} ${e.blockedURI}`));
		});
		await openApp(page);
		await rawCall(page, 'share stop');
		// The host's page is served under a policy that runs its own scripts alone.
		const served = await page.request.get('/');
		expect(served.headers()['content-security-policy']).toMatch(/script-src 'self' 'sha256-/);
		const guestContext = await browser.newContext();
		try {
			await rawCall(page, 'share start', {});
			const made = await rawCall(page, 'share invite', { role: 'editor' });
			const guest = await guestContext.newPage();
			await joinAs(guest, made.result.link);

			const PAYLOADS = [
				'<img src=x onerror="window.__pwned=1">',
				'<svg onload="window.__pwned=2"></svg>',
				'[click](javascript:window.__pwned=3)',
				'"><script>window.__pwned=4</script>',
				'red; background: url(https://evil.example/leak)'
			];
			const node = await addReadyNode(guest, 'LFO');
			await rawCall(guest, 'variable group add', { group: 'g' });
			const born = (await rawCall(guest, 'machine add', {})).result;
			expect(born, 'a guest makes a machine').toBeTruthy();
			const machine = born?.name ?? born?.id;
			let accepted = 0;
			for (const [i, p] of PAYLOADS.entries()) {
				const tries = [
					rawCall(guest, 'node edit', { node, name: p }),
					rawCall(guest, 'variable group add', { group: p }),
					rawCall(guest, 'variable entry add', { name: `g.v${i}`, value: p }),
					machine ? rawCall(guest, 'machine state add', { machine, name: p }) : Promise.resolve({ error: 'no machine' }),
					machine ? rawCall(guest, 'machine playhead add', { machine, color: p }) : Promise.resolve({ error: 'no machine' })
				];
				for (const r of await Promise.all(tries)) if (!r.error) accepted++;
			}
			// The names are refused (a name is an identifier); the values, the state names and a
			// colour where it is one are taken: both are fine, so long as nothing the host is shown runs.
			expect(accepted).toBeGreaterThan(0);

			// The host looks at every place these land: the canvas, the variables, the machine.
			for (const type of ['node-editor', 'variables', 'machine']) {
				await setPanelType(page, type);
				await expect.poll(() => page.evaluate(() => (window as any).goofi.query.panels()[0]?.type)).toBe(type);
				expect(await page.evaluate(() => (window as any).__pwned), `nothing ran on the ${type} panel`).toBeUndefined();
				expect(await page.locator('[onerror], [onload], a[href^="javascript:" i]').count(), `no live handler on the ${type} panel`).toBe(0);
			}
			expect(await page.evaluate(() => (window as any).__violations), 'the app ran within its policy').toEqual([]);
		} finally {
			await restorePanelType(page);
			await guestContext.close();
			await rawCall(page, 'share stop');
		}
	});

	test('a node the host hides is a closed box to a guest', async ({ page, browser }) => {
		await openApp(page);
		await rawCall(page, 'share stop');
		const guestContext = await browser.newContext();
		try {
			const secret = await addReadyNode(page, 'LFO', [40, 40]);
			await rawCall(page, 'node edit', { node: secret, name: 'canarysecret' });
			// Hidden from the inspector's own head, and marked on the host's card.
			await selectNode(page, secret);
			const inspector = page.getByTestId('auto-side-panel');
			await inspector.getByTestId('inspector-hide').click();
			await expect(page.locator(`.svelte-flow__node[data-id="${secret}"]`).getByTestId('node-hidden-mark')).toBeVisible();
			await expect(inspector.getByTestId('inspector-hide')).toHaveAttribute('aria-pressed', 'true');

			await rawCall(page, 'share start', {});
			const made = await rawCall(page, 'share invite', { role: 'editor' });
			const guest = await guestContext.newPage();
			await joinAs(guest, made.result.link);
			const box = guest.locator(`.svelte-flow__node[data-id="${secret}"]`);
			await expect(box.getByTestId('hidden-node')).toBeVisible();
			await expect(box).toContainText('Hidden by the host');
			await expect(guest.locator('body')).not.toContainText('canarysecret');
			expect(await guest.evaluate(() => document.documentElement.outerHTML)).not.toContain('canarysecret');
			// Selected, it says only that it is the host's; and the guest is offered no way to hide.
			await selectNode(guest, secret);
			await expect(guest.getByTestId('param-hidden')).toBeVisible();
			const mine = await addReadyNode(guest, 'LFO', [300, 40]);
			await selectNode(guest, mine);
			await expect(guest.getByTestId('auto-side-panel').getByTestId('node-name')).toBeVisible();
			await expect(guest.getByTestId('inspector-hide')).toHaveCount(0);

			// Shown again, the guest sees it whole.
			await selectNode(page, secret);
			await page.getByTestId('auto-side-panel').getByTestId('inspector-hide').click();
			await expect(box).toContainText('canarysecret');
			await expect(box.getByTestId('hidden-node')).toHaveCount(0);
		} finally {
			await rawCall(page, 'share stop');
			await guestContext.close();
		}
	});

	test('a viewer watches and changes nothing', async ({ page, browser }) => {
		await openApp(page);
		await rawCall(page, 'share stop');
		const guestContext = await browser.newContext();
		try {
			await rawCall(page, 'share start', {});
			const made = await rawCall(page, 'share invite', { role: 'viewer' });
			const guest = await guestContext.newPage();
			await joinAs(guest, made.result.link);
			const uid = await addReadyNode(page, 'LFO');
			await expect.poll(async () => (await nodes(guest)).map((n) => n.uid)).toContain(uid);
			const refused = await rawCall(guest, 'node add', { type: 'signal:Constant' });
			expect(refused.error).toContain('is refused');
			expect((await nodes(page)).length).toBe(1);
		} finally {
			await guestContext.close();
			await rawCall(page, 'share stop');
		}
	});
});
