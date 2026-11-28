import type { ParamBase, NumParam, BoolParam, StringParam, PulseParam, UnknownParam } from '$lib/api/types';

/** Param descriptors with every field the client reads, overridden where a test cares. */
const base: ParamBase = {
	default: null,
	doc: null,
	refreshable: false,
	expression: null,
	mode: 'constant',
	error: null,
	section: 0,
	show: [],
	role: null
};

export const floatParam = (over: Partial<NumParam> = {}): NumParam => ({
	...base,
	type: 'num',
	value: 0,
	default: 0,
	vmin: 0,
	vmax: 1,
	int: false,
	options: [],
	face: 'plain',
	...over
});
export const intParam = (over: Partial<NumParam> = {}): NumParam => ({
	...floatParam(),
	int: true,
	vmax: 10,
	...over
});
export const boolParam = (over: Partial<BoolParam> = {}): BoolParam => ({
	...base,
	type: 'bool',
	value: false,
	default: false,
	...over
});
export const stringParam = (over: Partial<StringParam> = {}): StringParam => ({
	...base,
	type: 'string',
	value: '',
	default: '',
	options: null,
	...over
});
export const pulseParam = (over: Partial<PulseParam> = {}): PulseParam => ({
	...base,
	type: 'pulse',
	value: null,
	default: null,
	...over
});
export const unknownParam = (over: Partial<UnknownParam> = {}): UnknownParam => ({
	...base,
	type: 'unknown',
	value: null,
	default: null,
	...over
});
