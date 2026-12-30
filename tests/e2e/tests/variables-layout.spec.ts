import { test, expect } from '@playwright/test';
import { openApp, resetPatch, setPanelType } from '../lib/app';

test.use({ hasTouch: true });

test('variables are authored in the panel', async ({ page }) => {
	await openApp(page);
	try {
		await setPanelType(page, 'variables');
		const panel = page.getByTestId('variables-panel');
		await page.setViewportSize({ width: 390, height: 844 });

		// A new group opens its name for typing.
		await panel.getByTestId('variable-add-group-btn').tap();
		let group = panel.locator('[data-group="group0"]');
		let input = group.getByTestId('variable-group-name');
		await expect(input).toBeFocused();
		await expect(input).toHaveValue('group0');
		await input.fill('fresh');
		await input.press('Enter');
		group = panel.locator('[data-group="fresh"]');
		await expect(group).toBeVisible();

		// A new entry opens its name too.
		await group.getByTestId('variable-group-toggle').tap();
		const add = group.getByTestId('variable-add-in');
		await add.tap();
		let row = group.locator('[data-name="fresh.entry0"]');
		await expect(row.getByTestId('variable-name')).toBeFocused();
		await add.tap();
		await expect(group.getByTestId('variable-row')).toHaveCount(2);

		// An entry is renamed, typed and valued in its row.
		row = group.locator('[data-name="fresh.entry1"]');
		await expect(row.getByTestId('variable-name')).toBeFocused();
		await row.getByTestId('variable-name').fill('message');
		await row.getByTestId('variable-name').press('Enter');
		row = group.locator('[data-name="fresh.message"]');
		await row.getByTestId('variable-type').locator('select').selectOption('text');
		await row.locator('input.ui-text[data-testid="variable-value"]').fill('hello');
		await row.getByTestId('variable-value').press('Enter');
		await expect.poll(() => page.evaluate(() => (window as any).goofi.query.variables()
			.find((entry: { name: string }) => entry.name === 'fresh.message'))).toMatchObject({ value: 'hello' });

		// A renamed group keeps its rows.
		await group.getByTestId('variable-group-edit').tap();
		input = group.getByTestId('variable-group-name');
		await expect(input).toBeFocused();
		await input.fill('renamed');
		await input.press('Enter');
		group = panel.locator('[data-group="renamed"]');
		await expect(group.getByTestId('variable-row')).toHaveCount(2);
	} finally {
		await resetPatch(page);
	}
});
