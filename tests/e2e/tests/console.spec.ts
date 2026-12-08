import { test, expect } from '@playwright/test';
import { rawCall } from '../lib/raw';
import { openApp, resetPatch, setPanelType } from '../lib/app';

test.use({ hasTouch: true });

test('console groups repeats, filters history and runs the shared op vocabulary', async ({ page }) => {
	await openApp(page);
	try {
		await setPanelType(page, 'console');
		for (const text of ['first message', 'middle message', 'first message']) {
			expect((await rawCall(page, 'log write', { text, component: 'fixture', level: 'warning' })).error).toBeUndefined();
		}
		const panel = page.getByTestId('console-panel');
		const filter = panel.getByRole('textbox', { name: 'Filter messages' });
		await filter.fill('fixture');
		const rows = panel.getByTestId('console-entry');
		await expect(rows).toHaveCount(2);
		await expect(rows.nth(0)).toContainText('middle message');
		await expect(rows.nth(1)).toContainText('first message');
		await expect(rows.nth(1).getByTestId('console-count')).toHaveText('×2');
		const input = panel.getByRole('textbox', { name: 'Console command' });
		await input.fill('variable entry add console.value --value 7');
		await input.press('Enter');
		await expect.poll(async () => (await rawCall(page, 'variable list')).result.variables?.some((e: any) => e.name === 'console.value')).toBe(true);
		await input.press('ArrowUp');
		await expect(input).toHaveValue('variable entry add console.value --value 7');
		// The log outlives a patch: a name of this run's own counts one row, whatever ran before.
		const unknown = `invalid-${Date.now()}`;
		await input.fill(unknown);
		await input.press('Enter');
		await filter.fill('unknown op');
		await expect(rows.filter({ hasText: unknown })).toHaveCount(1);
		await expect(panel.getByRole('alert')).toHaveCount(0);
		await input.fill('log li');
		await input.press('Tab');
		await expect(input).toHaveValue('log list ');
	} finally {
		await resetPatch(page);
	}
});
