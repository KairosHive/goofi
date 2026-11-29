import { describe, it, expect } from 'vitest';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

const css = readFileSync(fileURLToPath(new URL('../../app.css', import.meta.url)), 'utf8');

/** WCAG relative luminance + contrast ratio for #rrggbb hex colours. */
function channel(c: number): number {
	const s = c / 255;
	return s <= 0.03928 ? s / 12.92 : Math.pow((s + 0.055) / 1.055, 2.4);
}

function relativeLuminance(hex: string): number {
	const m = /^#?([0-9a-f]{6})$/i.exec(hex.trim());
	if (!m) throw new Error(`not a #rrggbb hex: ${hex}`);
	const n = parseInt(m[1], 16);
	return 0.2126 * channel((n >> 16) & 0xff) + 0.7152 * channel((n >> 8) & 0xff) + 0.0722 * channel(n & 0xff);
}

function contrastRatio(a: string, b: string): number {
	const la = relativeLuminance(a);
	const lb = relativeLuminance(b);
	const [hi, lo] = la >= lb ? [la, lb] : [lb, la];
	return (hi + 0.05) / (lo + 0.05);
}

/** Resolve a `--token` to its #rrggbb value from the :root block (one level of var() alias). */
function token(name: string): string {
	const re = new RegExp(`--${name}\\s*:\\s*([^;]+);`);
	const m = re.exec(css);
	if (!m) throw new Error(`token --${name} not found`);
	const v = m[1].trim();
	const alias = /^var\(--([a-z0-9-]+)\)$/i.exec(v);
	return alias ? token(alias[1]) : v;
}

describe('elevation ladder', () => {
	const steps = ['bg', 'surface-1', 'surface-2', 'surface-3', 'surface-4'].map(token);
	it('is monotonically lighter', () => {
		for (let i = 1; i < steps.length; i++) {
			expect(relativeLuminance(steps[i])).toBeGreaterThan(relativeLuminance(steps[i - 1]));
		}
	});
	it('steps each ≥ 1.08:1 (a real visible increment, unlike the old flat ladder)', () => {
		for (let i = 1; i < steps.length; i++) {
			expect(contrastRatio(steps[i], steps[i - 1])).toBeGreaterThanOrEqual(1.08);
		}
	});
});

describe('text tiers on --bg', () => {
	const bg = token('bg');
	it('--text ≥ 7:1', () => expect(contrastRatio(token('text'), bg)).toBeGreaterThanOrEqual(7));
	it('--text-dim ≥ 4.5:1', () => expect(contrastRatio(token('text-dim'), bg)).toBeGreaterThanOrEqual(4.5));
	it('--text-muted ≥ 3:1 on --bg and on --surface-2', () => {
		expect(contrastRatio(token('text-muted'), bg)).toBeGreaterThanOrEqual(3);
		expect(contrastRatio(token('text-muted'), token('surface-2'))).toBeGreaterThanOrEqual(3);
	});
	// `--surface-3` is the lightest surface text sits on. `--surface-4` is a control fill, not a
	// text background, so only the two stronger text tiers are asserted on it.
	it('stronger tiers stay legible on the widened surfaces', () => {
		expect(contrastRatio(token('text'), token('surface-4'))).toBeGreaterThanOrEqual(4.5);
		expect(contrastRatio(token('text-dim'), token('surface-4'))).toBeGreaterThanOrEqual(3);
		expect(contrastRatio(token('text-muted'), token('surface-3'))).toBeGreaterThanOrEqual(3);
	});
});

describe('borders read as a light hairline, never an inverted groove', () => {
	it('--border and --border-strong are lighter than --surface-4', () => {
		const s4 = relativeLuminance(token('surface-4'));
		expect(relativeLuminance(token('border'))).toBeGreaterThan(s4);
		expect(relativeLuminance(token('border-strong'))).toBeGreaterThan(s4);
	});
});

describe('semantic + dtype colours stay legible on the lightest surface', () => {
	const s4 = token('surface-4');
	const marks = ['success', 'warning', 'danger', 'info', 'dtype-array', 'dtype-string', 'dtype-table', 'dtype-audio', 'dtype-texture'];
	for (const t of [...marks, 'engine-signal', 'engine-audio', 'engine-graphics', 'engine-vst']) {
		it(`--${t} ≥ 3:1 on --surface-4`, () => expect(contrastRatio(token(t), s4)).toBeGreaterThanOrEqual(3));
	}
});

describe('ink on a filled semantic surface is one answer, and AA-legible', () => {
	for (const t of ['accent', 'danger']) {
		it(`--on-${t} clears AA (4.5:1) on --${t}`, () =>
			expect(contrastRatio(token(`on-${t}`), token(t))).toBeGreaterThanOrEqual(4.5));
	}
});

describe('scale tokens exist and are ordered', () => {
	function px(name: string): number {
		const m = new RegExp(`--${name}\\s*:\\s*([0-9.]+)rem`).exec(css);
		if (!m) throw new Error(`--${name} not a rem token`);
		return parseFloat(m[1]);
	}
	it('spacing is an 8-step ascending rem scale', () => {
		const steps = [1, 2, 3, 4, 5, 6, 7, 8].map((n) => px(`space-${n}`));
		for (let i = 1; i < steps.length; i++) expect(steps[i]).toBeGreaterThan(steps[i - 1]);
	});
	it('type is a 5-step ascending rem scale', () => {
		const steps = ['micro', 'small', 'body', 'strong', 'title'].map((r) => px(`fs-${r}`));
		for (let i = 1; i < steps.length; i++) expect(steps[i]).toBeGreaterThan(steps[i - 1]);
	});
});

describe('the success green is differentiated from the accent', () => {
	it('--success and --accent are perceptually separated (>1.1:1)', () => {
		expect(contrastRatio(token('success'), token('accent'))).toBeGreaterThan(1.1);
	});
});

/* The syntax-highlighting family: why it is measured on --surface-1 at AA is in app.css. */
describe('syntax colours clear the AA floor on the editor background', () => {
	const SYN = [
		'keyword',
		'name',
		'function',
		'literal',
		'type',
		'operator',
		'comment',
		'string',
		'punct'
	];
	const editorBg = token('surface-1');
	for (const t of SYN) {
		it(`--syn-${t} ≥ 4.5:1 on --surface-1`, () =>
			expect(contrastRatio(token(`syn-${t}`), editorBg)).toBeGreaterThanOrEqual(4.5));
	}
	// A conventional scheme's whole value is that the roles are TOLD APART at a glance; two rungs
	// resolving to one hex would silently collapse two of them.
	it('names nine distinct inks', () => {
		expect(new Set(SYN.map((t) => token(`syn-${t}`))).size).toBe(SYN.length);
	});
});
