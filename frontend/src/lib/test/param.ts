import { PARAM_BASE, type NumParam, type StringParam, type PulseParam } from '#lib/api/types.ts';

/** Param descriptors with every field the client reads, overridden where a test cares. */
export const floatParam = (over: Partial<NumParam> = {}): NumParam => ({
	...PARAM_BASE,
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
export const stringParam = (over: Partial<StringParam> = {}): StringParam => ({
	...PARAM_BASE,
	type: 'string',
	value: '',
	default: '',
	options: null,
	...over
});
export const pulseParam = (over: Partial<PulseParam> = {}): PulseParam => ({
	...PARAM_BASE,
	type: 'pulse',
	value: null,
	default: null,
	...over
});
