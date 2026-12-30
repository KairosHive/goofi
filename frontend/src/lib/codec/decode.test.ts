import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { afterAll, beforeAll, describe, expect, it, vi } from 'vitest';
import { decodeData, type ArrayData, type DataFrame } from './decode';

/** Cross-language codec parity: the fixture is written by the Rust encoder
 * (`cargo test -p goofi-tests codec_golden::`) and decoded here. */
const GOLDEN = JSON.parse(
	readFileSync(fileURLToPath(new URL('../../../../tests/codec_golden.json', import.meta.url)), 'utf-8')
) as { entries: { name: string; hex: string; decoded: Decoded }[] };

interface Decoded {
	dtype: 'ARRAY' | 'STRING' | 'TABLE';
	meta: Record<string, unknown>;
	arrayDtype?: string;
	shape?: number[];
	/** JSON has no NaN or infinity: the fixture spells those as the strings `Number` reads. */
	values?: (number | string)[];
	value?: string;
	entries?: Record<string, Decoded>;
}

const bytes = (hex: string): ArrayBuffer => Uint8Array.from(hex.match(/../g)!, (b) => parseInt(b, 16)).buffer;

function checkDecoded(frame: DataFrame, exp: Decoded): void {
	expect(frame.dtype).toBe(exp.dtype);
	expect(frame.meta).toEqual(exp.meta);
	if (exp.dtype === 'ARRAY') {
		const a = frame.data as ArrayData;
		expect(a.dtype).toBe(exp.arrayDtype);
		expect(a.shape).toEqual(exp.shape);
		expect(Array.from(a.values)).toEqual(exp.values!.map(Number));
	} else if (exp.dtype === 'STRING') {
		expect(frame.data).toBe(exp.value);
	} else {
		const tbl = frame.data as Record<string, DataFrame>;
		expect(Object.keys(tbl).sort()).toEqual(Object.keys(exp.entries!).sort());
		for (const [k, sub] of Object.entries(exp.entries!)) checkDecoded(tbl[k], sub);
	}
}

describe('codec golden parity (rust encode → ts decode)', () => {
	for (const entry of GOLDEN.entries) {
		it(`decodes ${entry.name} as the encoder meant it`, () => {
			checkDecoded(decodeData(bytes(entry.hex)), entry.decoded);
		});
	}
});

describe('codec golden parity on an engine without Float16Array', () => {
	beforeAll(() => vi.stubGlobal('Float16Array', undefined));
	afterAll(() => vi.unstubAllGlobals());

	for (const entry of GOLDEN.entries.filter((e) => e.name.includes('f16'))) {
		it(`widens ${entry.name} bit by bit`, () => {
			checkDecoded(decodeData(bytes(entry.hex)), entry.decoded);
		});
	}
});
