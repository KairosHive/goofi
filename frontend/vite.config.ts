import adapter from '@sveltejs/adapter-static';
import { vitePreprocess } from '@sveltejs/vite-plugin-svelte';
import { sveltekit } from '@sveltejs/kit/vite';
import { defineConfig } from 'vitest/config';

const BRIDGE = process.env.GOOFI_BRIDGE ?? 'http://127.0.0.1:8000';
/** Every bridge route the app opens or fetches; the dev server serves the rest. */
const ROUTES = ['/control', '/params', '/presence', '/audio', '/data', '/patch.gfi', '/exec', '/plugins', '/term'];

export default defineConfig({
	plugins: [
		sveltekit({
			preprocess: vitePreprocess(),
			adapter: adapter({ fallback: 'index.html', strict: false })
		})
	],
	// panelty ships TypeScript source, which the dependency optimizer cannot compile.
	optimizeDeps: { exclude: ['panelty'] },
	server: {
		proxy: Object.fromEntries(ROUTES.map((route) => [route, { target: BRIDGE, ws: true, changeOrigin: true }]))
	},
	test: {
		projects: [
			{
				// A rune test runs on Svelte's CLIENT runtime, where an effect runs and a derived is
				// cached: what a test of the store's reactivity has to see, and what a DOM environment
				// selects. Nothing here mounts a component.
				extends: true,
				resolve: { conditions: ['browser'] },
				test: { name: 'runes', environment: 'happy-dom', include: ['src/**/*.svelte.test.ts'] }
			},
			{
				extends: true,
				test: { name: 'plain', environment: 'node', include: ['src/**/*.test.ts'], exclude: ['src/**/*.svelte.test.ts'] }
			}
		]
	}
});
