import { defineConfig, devices, type ReporterDescription } from '@playwright/test';
import os from 'node:os';
import path from 'node:path';

// ONE BACKEND PER WORKER, on consecutive ports from BASE_PORT. Playwright re-loads this config
// inside each worker and sets TEST_PARALLEL_INDEX there — the worker's SLOT, stable across a
// restart — so the port derives per worker without a spec knowing that a port exists.
// `globalSetup.ts` spawns the fleet against the same arithmetic and reaps it after.
export const BASE_PORT = Number(process.env.GOOFI_E2E_PORT ?? 8500);
const SLOT = Number(process.env.TEST_PARALLEL_INDEX ?? 0);
const PORT = BASE_PORT + SLOT;
export const BASE_URL = `http://127.0.0.1:${PORT}`;
export const REPO_ROOT = path.resolve(__dirname, '../..');
export const LOG_DIR = path.join(__dirname, 'test-results', 'backend');
export const BIN = process.env.GOOFI_E2E_BIN ?? path.join(REPO_ROOT, 'target', 'debug', `goofi${process.platform === 'win32' ? '.exe' : ''}`);
// A backend's test-scoped home, one per slot: a recovery one spec plants must not be offered to
// another worker's page, where its modal takes the focus that spec is typing into.
export const HOMES = path.join(__dirname, 'test-results', 'goofi-home');
export const homeOf = (slot: number): string => path.join(HOMES, String(slot));
export const E2E_HOME = homeOf(SLOT);

// Half the cores, capped at 8, so a small machine scales DOWN rather than up; the other gate anyone
// running this also runs is `cargo test --workspace`, and a suite that starves a build is a suite
// people stop running.
const WORKERS = Number(
	process.env.GOOFI_E2E_WORKERS ?? Math.max(1, Math.min(8, Math.floor(os.cpus().length / 2)))
);

const INTEGRITY = /integrity\.spec\.ts$/;

/** What a wait may take: paid only by a failure, so a busy runner never reaches it. */
export const WAIT = 60_000;

/** Both suites report alike. On CI each failure is also an annotation on the run, read without
 *  opening a log. */
export const REPORTER: ReporterDescription[] = [
	['list'],
	['html', { open: 'never' }],
	...(process.env.CI ? [['github'] as ReporterDescription] : [])
];

export default defineConfig({
	testDir: './tests',
	// A worker owns its backend alone, so the specs that share one are the ones that landed on the
	// same worker, and they still run one after another.
	fullyParallel: false,
	workers: WORKERS,
	globalSetup: './globalSetup.ts',
	forbidOnly: !!process.env.CI,
	retries: 0,
	reporter: REPORTER,
	// Every test here is a SESSION — one boot, then a long ordered walk — so the budget is a
	// session's, not an assertion's.
	timeout: 5 * WAIT,
	expect: { timeout: WAIT, toPass: { timeout: WAIT } },
	use: {
		baseURL: BASE_URL,
		actionTimeout: WAIT,
		headless: true,
		// Kept for a failed test alone: with no retries, a trace on the first retry is never written,
		// and a failure seen once on CI needs its socket frames and screenshots to be read at all.
		trace: 'retain-on-failure'
	},
	// The projects are the geometries the specs are asked in. Only the
	// integrity sweep is asked more than once: it is the responsive test, and re-asking it is what
	// makes it one.
	projects: [
		{ name: 'desktop', testIgnore: /touch\.spec\.ts$/ },
		{
			name: 'phone',
			testMatch: /(touch|integrity|params|machine|timeline)\.spec\.ts$/,
			use: { ...devices['Pixel 7'] }
		},
		{
			name: 'phone-landscape',
			testMatch: INTEGRITY,
			use: { ...devices['Pixel 7 landscape'] }
		},
		{
			name: 'tablet',
			testMatch: INTEGRITY,
			use: { ...devices['Galaxy Tab S4'] }
		}
	]
});
