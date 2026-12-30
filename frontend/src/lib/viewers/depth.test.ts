import { describe, expect, it } from 'vitest';
import { sampleRange, toUnit } from './depth';

describe('the 8-bit viewer hop', () => {
	it('reads the range the texels span off the meta', () => {
		expect(sampleRange('|u1', { reduced: { depth: { lo: -2, hi: 2 } } })).toEqual([-2, 2]);
	});

	it('answers null for an f32 frame, and [0, 1] for texels that carry no range', () => {
		expect(sampleRange('<f4', { reduced: { depth: { lo: -2, hi: 2 } } })).toBeNull();
		expect(sampleRange('|u1', {})).toEqual([0, 1]);
		expect(sampleRange('|u1', undefined)).toEqual([0, 1]);
		expect(sampleRange('|u1', { reduced: { orig_len: 8 } })).toEqual([0, 1]);
	});

	it('maps a texel back into the frame’s units', () => {
		expect(toUnit(0, [-2, 2])).toBe(-2);
		expect(toUnit(255, [-2, 2])).toBe(2);
		expect(toUnit(0, [0, 1])).toBe(0);
		expect(toUnit(255, [0, 1])).toBe(1);
	});
});
