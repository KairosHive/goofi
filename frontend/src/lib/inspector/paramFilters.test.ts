import { describe, expect, it } from 'vitest';
import type { ParamDescriptor } from '#lib/api/types.ts';
import {
	admits,
	shown,
	isModified,
	settleNonDefault,
	SHOW_ALL,
	type Baseline,
	type Filters,
	type NonDefault
} from './paramFilters';
import { floatParam, stringParam } from '#lib/test/param.ts';

const float = (value: number, dflt: number): ParamDescriptor => floatParam({ value, default: dflt });

const expr = (text: string, value = 0.5, dflt = 0.5): ParamDescriptor =>
	floatParam({ value, default: dflt, mode: 'expression', expression: text });


const F = (f: Partial<Filters>): Filters => ({ ...SHOW_ALL, ...f });

/** The list a settled document leaves, from nothing — what the inspector's effect holds. */
const listOf = (groups: Parameters<typeof settleNonDefault>[1], b?: Baseline): NonDefault =>
	settleNonDefault(new Map(), groups, b);
const NONE: NonDefault = new Map();

describe('isModified', () => {
	it('is true for a param told to run its node, whatever it holds', () => {
		expect(isModified({ ...float(0.5, 0.5), trigger: true })).toBe(true);
	});

	it('is false once a clear recorded the flag, on a pulse too', () => {
		const base = { 'g/level': { value: 0.5, mode: 'constant', expression: '', trigger: true }, 'g/fire': { trigger: true } };
		expect(isModified({ ...float(0.5, 0.5), trigger: true }, base, 'g', 'level')).toBe(false);
		expect(isModified({ type: 'pulse', trigger: true } as ParamDescriptor, base, 'g', 'fire')).toBe(false);
		expect(isModified(float(0.5, 0.5), base, 'g', 'level')).toBe(true);
	});

	it('is false for a param still sitting on its declared default', () => {
		expect(isModified(float(0.5, 0.5))).toBe(false);
	});

	it('is true once the value has moved — which is how a knob turned in a plugin window shows up', () => {
		expect(isModified(float(0.7, 0.5))).toBe(true);
	});

	it('is true for a newly bound expression, because binding one IS a change', () => {
		expect(isModified(expr('t'))).toBe(true);
	});

	// The whole point of Clear: a preset moved these, and after clearing they are the new zero.
	it('is false once a baseline records the value it now holds', () => {
		const b: Baseline = { 'common/frequency': { value: 0.7, mode: 'constant', expression: '' } };
		expect(isModified(float(0.7, 0.5), b, 'common', 'frequency')).toBe(false);
	});

	it('is true again once the value moves off the recorded baseline', () => {
		const b: Baseline = { 'common/frequency': { value: 0.7, mode: 'constant', expression: '' } };
		expect(isModified(float(0.9, 0.5), b, 'common', 'frequency')).toBe(true);
	});
});

describe('the source set', () => {
	it('admits only the modes still ticked', () => {
		const mapped = F({ sources: ['expression'] });
		expect(admits(mapped, expr('t'), NONE)).toBe(true);
		expect(admits(mapped, float(0.5, 0.5), NONE)).toBe(false);
	});
});

describe('admits', () => {
	const groups = { common: { curve: expr('t'), frequency: float(0.7, 0.5) } };

	// AND, not OR: the source set says WHERE a value comes from and non-default says WHETHER it has
	// moved, so a reader after "the expression I have edited" narrows on both.
	it('ANDs the source set with the non-default list', () => {
		const both = F({ nonDefault: true, sources: ['expression'] });
		const list = listOf(groups);
		expect(admits(both, expr('t'), list, 'common', 'curve')).toBe(true);
		expect(admits(both, float(0.7, 0.5), list, 'common', 'frequency')).toBe(false);
	});
});

describe('settleNonDefault', () => {
	const groups = {
		common: { frequency: float(0.7, 0.5), amplitude: float(0.5, 0.5) },
		shape: { curve: expr('t'), target: expr("nd('lfo')") }
	};

	// The list is the NODE's, because the clear beside it is: it says what pressing that would take
	// back, not what the fronted tab happens to hold.
	it('gathers across every group, whichever tab is fronted', () => {
		expect([...listOf(groups).keys()].sort()).toEqual([
			'common/frequency',
			'shape/curve',
			'shape/target'
		]);
	});

	it('holds a row only until its pointer gesture ends', () => {
		const moved = { common: { frequency: float(0.7, 0.5) } };
		const list = listOf(moved);
		const onDefault = { common: { frequency: float(0.5, 0.5) } };
		const dragging = settleNonDefault(list, onDefault, undefined, 'common/frequency');
		expect(dragging.has('common/frequency')).toBe(true);
		const ended = settleNonDefault(dragging, onDefault);
		expect(ended.size).toBe(0);
		const base = { 'common/frequency': { value: 0.5 } };
		expect(settleNonDefault(ended, onDefault, base).size).toBe(0);
		expect(settleNonDefault(ended, moved, base).has('common/frequency')).toBe(true);
	});

	// The reported case: a preset moves hundreds of params, and Clear takes them back to zero.
	it('empties on the clear that moves every zero point, and refills as one moves again', () => {
		const list = listOf(groups);
		expect(list.size).toBe(3);
		const b: Baseline = {
			'common/frequency': { value: 0.7, mode: 'constant', expression: '' },
			'common/amplitude': { value: 0.5, mode: 'constant', expression: '' },
			'shape/curve': { value: 0.5, mode: 'expression', expression: 't' },
			'shape/target': { value: 0.5, mode: 'expression', expression: "nd('lfo')" }
		};
		const cleared = settleNonDefault(list, groups, b);
		expect(cleared.size).toBe(0);
		const moved = { ...groups, common: { ...groups.common, frequency: float(0.9, 0.5) } };
		expect([...settleNonDefault(cleared, moved, b).keys()]).toEqual(['common/frequency']);
	});
});

describe('shown', () => {
	const count = (value: number): ParamDescriptor =>
		floatParam({ value, default: 2, vmin: 1, vmax: 4, int: true, role: { as: 'count', section: 'stops', widget: null } });
	const slot = (n: number): ParamDescriptor => floatParam({ role: { as: 'member', section: 'stops', base: 'at', slot: n } });
	const groups = { ramp: { stops: count(2), at_0: slot(0), at_1: slot(1), at_2: slot(2) } };

	it('shows the slots the count has opened and hides the rest', () => {
		expect(shown(groups, 'ramp', 'stops')).toBe(true);
		expect(shown(groups, 'ramp', 'at_1')).toBe(true);
		expect(shown(groups, 'ramp', 'at_2')).toBe(false);
		expect(shown({ ramp: { ...groups.ramp, stops: count(3) } }, 'ramp', 'at_2')).toBe(true);
	});

	// A normalizer: `elementwise` exists outside instant mode, and `axes` goes while it is on. In
	// instant mode `elementwise` is absent, so its rule about `axes` cannot hide it.
	const str = (value: string): ParamDescriptor => stringParam({ value, default: value, options: [] });
	const rule = (name: string, ...any_of: string[]) => ({ group: 'window', name, any_of });
	const norm = (mode: string, elementwise: boolean) => ({
		window: {
			mode: str(mode),
			elementwise: { ...str(String(elementwise)), type: 'bool', value: elementwise, show: [rule('mode', 'buffered', 'buffer')] } as ParamDescriptor,
			axes: { ...str(''), show: [rule('elementwise', 'false')] },
			both: { ...str(''), show: [rule('mode', 'buffer'), rule('elementwise', 'false')] }
		}
	});

	it('needs every rule, and lets a hidden controller through', () => {
		expect(shown(norm('buffered', true), 'window', 'axes')).toBe(false);
		expect(shown(norm('buffered', false), 'window', 'axes')).toBe(true);
		expect(shown(norm('instant', true), 'window', 'elementwise')).toBe(false);
		expect(shown(norm('instant', true), 'window', 'axes'), 'the hidden toggle cannot hide it').toBe(true);
		expect(shown(norm('buffered', false), 'window', 'both'), 'one failing rule hides').toBe(false);
		expect(shown(norm('buffer', false), 'window', 'both')).toBe(true);
	});
});
