import { test, expect } from '@playwright/test';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { openApp } from '../lib/app';
import { rawCall } from '../lib/raw';

test('a save over a file asks, and a refused load says why', async ({ page }) => {
	const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'goofi-save-'));
	await openApp(page);
	try {
		const target = path.join(dir, 'held.gfi');
		fs.writeFileSync(target, 'keep this file');
		await page.getByTestId('topbar-save-caret').click();
		await page.getByText('Save As…', { exact: true }).click();
		const browser = page.getByTestId('fs-browser');
		const pathInput = browser.getByTestId('fs-path-input');
		await pathInput.fill(dir);
		await pathInput.press('Enter');
		await browser.getByTestId('fs-filename').fill('held');
		await browser.getByTestId('fs-save').click();
		await expect(page.getByTestId('fs-replace-dialog')).toBeVisible();
		expect(fs.readFileSync(target, 'utf8')).toBe('keep this file');
		await page.getByTestId('fs-replace-dialog').getByRole('button', { name: 'Cancel' }).click();
		await expect(browser).toBeVisible();
		await browser.getByTestId('fs-save').click();
		await page.getByTestId('fs-replace').click();
		await expect(browser).toBeHidden();
		await expect.poll(() => fs.readFileSync(target).subarray(0, 2).toString()).toBe('PK');

		await page.getByTestId('topbar-load').click();
		// A refused load keeps the dialog up with the server's reason, and Back returns to the list.
		await browser.locator('input[type=file]').setInputFiles({
			name: 'broken.gfi', mimeType: 'application/octet-stream', buffer: Buffer.from('not a zip')
		});
		await expect(browser.getByTestId('progress-failure')).toBeVisible();
		await expect(browser.getByTestId('progress-failure')).not.toHaveText('');
		await expect(browser.getByTestId('fs-upload'), 'the browser stage left with the list').toHaveCount(0);
		await expect(page.getByTestId('toast')).toHaveCount(0);
		await browser.getByTestId('fs-back').click();
		// A load runs inside the dialog: it closes once the patch is up.
		await browser.getByTestId('fs-entry').filter({ hasText: 'held.gfi' }).click();
		await browser.getByTestId('fs-open').click();
		await expect(browser).toBeHidden();
	} finally {
		await rawCall(page, 'session new');
		fs.rmSync(dir, { recursive: true, force: true });
	}
});
