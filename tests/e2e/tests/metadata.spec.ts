import { test, expect } from '@playwright/test';
import { openApp } from '../lib/app';
import { rawCall, writeNode } from '../lib/raw';
import { addNode, selectNode, updateParam } from '../lib/goofi';

test('metadata fits inline and expands only when it has more to show', async ({ page }) => {
	await openApp(page);
	try {
		await writeNode(page, 'metadata_rows.py', `import goofi
import numpy as np
class MetadataRows(goofi.SignalNode):
    PRODUCER = True
    OUTPUTS = {"out": goofi.DataType.ARRAY}
    PARAMS = {"test": {"shorten": goofi.BoolParam(False)}}
    def process(self):
        return np.array([1.0]), {
            "short": 250,
            "list": [1, 2],
            "object": {"a": 1, "b": 2},
            "long": "done" if self.params.test.shorten else "start " + "long value " * 40,
            "lines": "first line\\nsecond line",
            "coordinates": list(range(300)),
        }
`);
		const uid = await addNode(page, 'MetadataRows');
		await selectNode(page, uid);
		const row = (key: string) => page.locator(`[data-meta-key="${key}"]`);
		await expect(row('short').locator('.preview')).toHaveText('250');
		const long = row('long');
		await long.getByRole('button').click();
		await expect(long.locator('.value')).toHaveText('start ' + 'long value '.repeat(40));
		// A new frame changes the value while the row is expanded.
		await updateParam(page, uid, 'test', 'shorten', true);
		await expect(long.locator('.preview')).toHaveText('done');
	} finally {
		await rawCall(page, 'session new');
	}
});
