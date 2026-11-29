import { describe, expect, it } from 'vitest';
import { bisect, oklchRgba, seriesRgba } from './color';

const bytes = (c: number[]) => c.map((v) => Math.round(v * 255));

describe('series palette', () => {
	it('bisects the widest arc without moving earlier points', () => {
		expect([0, 1, 2, 3, 4, 5, 6, 7].map(bisect)).toEqual([0, 0.5, 0.25, 0.75, 0.125, 0.625, 0.375, 0.875]);
		for (const n of [8, 16, 64]) {
			const pts = Array.from({ length: n }, (_, i) => bisect(i)).sort((a, b) => a - b);
			const gaps = pts.map((p, k) => (k + 1 < n ? pts[k + 1] - p : 1 - p));
			expect(Math.min(...gaps)).toBeCloseTo(1 / n);
		}
		const pts = Array.from({ length: 11 }, (_, i) => bisect(i)).sort((a, b) => a - b);
		const gaps = pts.map((p, k) => (k + 1 < 11 ? pts[k + 1] - p : 1 - p));
		expect(Math.min(...gaps)).toBeGreaterThanOrEqual(1 / 22);
	});
	it('starts blue and never repeats within sixty-four series', () => {
		const [r, , b] = bytes(seriesRgba(0));
		expect(b - r).toBeGreaterThan(40);
		const seen = new Set(Array.from({ length: 64 }, (_, i) => bytes(seriesRgba(i)).join()));
		expect(seen.size).toBe(64);
	});
	it('keeps every colour inside the sRGB gamut', () => {
		for (let i = 0; i < 64; i++) for (const v of seriesRgba(i)) expect(v >= 0 && v <= 1).toBe(true);
		const [r, g, b] = bytes(oklchRgba(0.78, 0, 0));
		expect([g, b]).toEqual([r, r]);
	});
});
