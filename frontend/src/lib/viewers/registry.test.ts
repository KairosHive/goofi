import { describe, it, expect } from 'vitest';
import type { ViewerKind } from '#lib/api/vocab.ts';
import { viewSpecForKind, viewSpecsForKind, resolveKind, isRenderable, resolveSettings } from './registry';

const axes = (kind: ViewerKind, w: number, h: number, settings = {}) =>
	viewSpecForKind(kind, w, h, settings).reduce.map((r) => [r.dim, r.max]);

describe('viewSpecForKind', () => {
	it('a line caps its channels at what a plot tells apart and its samples at the width', () => {
		expect(axes('line', 1600, 300)).toEqual([
			[0, 32],
			[-1, 1600]
		]);
		expect(viewSpecForKind('line', 1600, 300).aspect, 'rows and samples are independent caps').toBeUndefined();
	});

	it('an image fits both pixel axes into its box, as one box, and takes its channels whole', () => {
		expect(axes('image', 1280, 720)).toEqual([
			[0, 720],
			[1, 1280],
			[2, 'whole']
		]);
		expect(viewSpecForKind('image', 1280, 720).aspect).toBe(true);
	});

	it('a trajectory subsamples its point axis, the last one, up to a cap, and keeps every row', () => {
		expect(axes('line', 800, 800, { mode: 'trajectory' })).toEqual([
			[0, 'whole'],
			[-1, 800]
		]);
		expect(axes('line', 8000, 600, { mode: 'trajectory' })[1]).toEqual([-1, 4096]);
	});

	it('a line parked on an image slot previews it as a box, and the two specs never overlap', () => {
		// Its line axes asked of an image would take the whole frame off a producer for a shape print.
		const [draws, preview] = viewSpecsForKind('line', 800, 600);
		expect(draws.ndim).toEqual([['le', 2]]);
		expect(preview.ndim).toEqual([
			['ge', 3],
			['le', 3]
		]);
		expect(preview.aspect).toBe(true);
		expect(viewSpecsForKind('image', 640, 480)).toEqual([viewSpecForKind('image', 640, 480)]);
	});
});

describe('resolveKind', () => {
	it('forces string/table viewers by dtype regardless of stored kind', () => {
		expect(resolveKind('STRING', 'image')).toBe('string');
		expect(resolveKind('TABLE', 'line')).toBe('table');
	});
	it('uses the stored kind for ARRAY, falling back to line', () => {
		expect(resolveKind('ARRAY', 'image')).toBe('image');
		expect(resolveKind('ARRAY', undefined)).toBe('line');
	});
});

describe('isRenderable', () => {
	const spec = (...shape: number[]) => ({ dtype: '<f4', shape, values: new Float32Array(shape.reduce((a, b) => a * b, 1)) });

	it('line draws 1-D and 2-D (C,N) — and nothing higher', () => {
		expect(isRenderable('line', spec(128), {})).toBe(true);
		expect(isRenderable('line', spec(4, 128), {})).toBe(true);
		// A line plot draws nothing above 2-D: a 3-D frame on the default kind must take the same
		// HighDimFallback a 4-D frame gets, not sit blank or frozen on the last 2-D frame.
		expect(isRenderable('line', spec(4, 4, 3), {})).toBe(false);
		expect(isRenderable('line', spec(2, 4, 4, 3), {})).toBe(false);
	});

	it('a trajectory wants pairs of rows; a brain a value per channel or a matrix between channels', () => {
		const trajectory = { mode: 'trajectory' };
		expect(isRenderable('line', spec(2, 128), trajectory)).toBe(true);
		expect(isRenderable('line', spec(128), trajectory)).toBe(false);
		expect(isRenderable('brain', spec(8), {})).toBe(true);
		expect(isRenderable('brain', spec(8, 8), {})).toBe(true);
		expect(isRenderable('brain', spec(8, 4), {}), 'the two axes may name different channels').toBe(true);
		expect(isRenderable('brain', spec(8), { mode: 'ring' })).toBe(false);
		expect(isRenderable('brain', spec(8, 8), { mode: 'topomap' })).toBe(false);
	});

	it('an image takes a plane or one to four channels', () => {
		expect(isRenderable('image', spec(4, 4), {})).toBe(true);
		expect(isRenderable('image', spec(4, 4, 3), {})).toBe(true);
		expect(isRenderable('image', spec(4, 4, 5), {})).toBe(false);
	});
});

describe('resolveSettings', () => {
	it('image asks the f32 only under a log scale, whose low end texels would lose', () => {
		expect(viewSpecForKind('image', 100, 100, { log: false }).depth).toBe('u8');
		expect(viewSpecForKind('image', 100, 100, { log: true }).depth).toBe('f32');
	});
});
