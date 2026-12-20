import { describe, expect, it } from 'vitest';
import { dotColor } from './layout';

describe('a playhead colour, as a style holds it', () => {
	it('keeps a plain colour', () => {
		for (const c of ['#abc', '#abcd', '#a1b2c3', '#a1b2c3d4', 'tomato']) expect(dotColor(c, 0)).toBe(c);
	});

	it('gives the palette colour for none, and for anything a style would read as more than a colour', () => {
		const palette = dotColor('', 1);
		for (const c of ['red; background: url(//evil.example/x)', 'url(x)', '#12345', 'rgb(1,2,3)', 'red}', 'a'.repeat(25), 'expression(alert(1))'])
			expect(dotColor(c, 1)).toBe(palette);
	});
});
