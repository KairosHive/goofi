import { describe, it, expect } from 'vitest';
import { zoomStep } from './doubleTapZoom';
import type { Viewport as FlowViewport } from '@xyflow/svelte';

describe('zoomStep', () => {
	const from: FlowViewport = { x: 40, y: -120, zoom: 0.85 };
	const anchor = { x: 300, y: 220 };
	const limits = { min: 0.05, max: 4 };

	/** Where a flow point is drawn, on one axis. The only thing an anchored zoom must not move. */
	const screenX = (v: FlowViewport, p: { x: number }): number => v.x + p.x * v.zoom;
	const screenY = (v: FlowViewport, p: { y: number }): number => v.y + p.y * v.zoom;

	it('holds the anchor under the same screen point, in and out', () => {
		for (const factor of [2, 0.5, 1.37]) {
			const to = zoomStep(from, anchor, factor, limits);
			expect(screenX(to, anchor), `x at x${factor}`).toBeCloseTo(screenX(from, anchor), 10);
			expect(screenY(to, anchor), `y at x${factor}`).toBeCloseTo(screenY(from, anchor), 10);
		}
	});

	it('holds the anchor AT the limit too — the clamp comes before the offset, not after', () => {
		// The bug this names: clamping the zoom but computing the pan from the unclamped one leaves
		// the canvas sliding under a finger that is no longer zooming anything.
		const to = zoomStep(from, anchor, 100, limits);
		expect(screenX(to, anchor)).toBeCloseTo(screenX(from, anchor), 10);
		expect(screenY(to, anchor)).toBeCloseTo(screenY(from, anchor), 10);
	});
});
