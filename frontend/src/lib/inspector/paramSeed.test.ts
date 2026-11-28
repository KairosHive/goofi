import { describe, it, expect } from 'vitest';
import { literalFor } from './paramSeed';
import { floatParam, boolParam, stringParam, pulseParam } from '$lib/test/param';

describe('the expression seed', () => {
	it('writes each value as the Python literal for it', () => {
		expect(literalFor(floatParam({ value: 2.5 }))).toBe('2.5');
		expect(literalFor(floatParam({ value: 3, int: true }))).toBe('3');
		expect(literalFor(floatParam({ value: [0.5, 1] }))).toBe('[0.5, 1]');
		expect(literalFor(boolParam({ value: true }))).toBe('True');
		expect(literalFor(boolParam({ value: false }))).toBe('False');
		expect(literalFor(stringParam({ value: 'sine' }))).toBe('"sine"');
	});

	it('seeds a pulse with False: it holds no value, and its source is a gate', () => {
		// `null` is what a JSON dump gives, and a Python expression of `null` never compiles.
		expect(literalFor(pulseParam())).toBe('False');
	});
});

