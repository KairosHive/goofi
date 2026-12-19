import { describe, it, expect } from 'vitest';
import { renderMarkdown } from './renderMarkdown';

// Report B14: StringViewer renders node-sourced text as markdown. A node can
// emit arbitrary strings, so the markdown→HTML path must neutralize injected
// markup and dangerous URL schemes while preserving normal formatting.
describe('renderMarkdown', () => {
	it('escapes raw HTML so injected event handlers cannot fire', () => {
		const out = renderMarkdown('<img src=x onerror=alert(1)>');
		// The tag is escaped to inert text — no live <img> element reaches the DOM.
		expect(out).not.toContain('<img');
		expect(out).toContain('&lt;img');
	});

	it('neutralizes javascript: URLs in links', () => {
		const out = renderMarkdown('[click](javascript:alert(1))');
		expect(out.toLowerCase()).not.toContain('javascript:');
		// The visible link text is preserved.
		expect(out).toContain('click');
	});

	it('neutralizes javascript: URLs in images', () => {
		const out = renderMarkdown('![x](javascript:alert(1))');
		expect(out.toLowerCase()).not.toContain('javascript:');
	});

	// A browser drops tabs and newlines inside a URL and the controls around it: a blocklist that
	// tests the raw text lets `java\tscript:` through. Every spelling here must come out inert.
	it.each([
		'[x](<java\tscript:alert(1)>)',
		'[x](<\u0001javascript:alert(1)>)',
		'[x](<java\nscript:alert(1)>)',
		'[x](JaVaScRiPt:alert(1))',
		'[x](vbscript:msgbox(1))',
		'[x](data:text/html,<script>alert(1)</script>)',
		'[x][r]\n\n[r]: <java\tscript:alert(1)>',
		'[x](<\u0000 javascript:alert(1)>)'
	])('leaves no live link for %j', (text) => {
		const out = renderMarkdown(text);
		expect(out).not.toMatch(/<a\s/);
	});

	it('keeps the links a note means', () => {
		for (const [text, href] of [
			['[docs](https://example.org/a?b=1)', 'https://example.org/a?b=1'],
			['[mail](mailto:a@b.c)', 'mailto:a@b.c'],
			['[here](#section)', '#section'],
			['[up](../x)', '../x']
		]) {
			expect(renderMarkdown(text)).toContain(`href="${href}"`);
		}
	});

	it('loads no image from another site', () => {
		for (const text of ['![a](https://evil.example/p.png)', '![a](//evil.example/p.png)', '![a](<\thttps://evil.example>)']) {
			const out = renderMarkdown(text);
			expect(out).not.toContain('<img');
		}
		expect(renderMarkdown('![a](/plugins/x/y.png)')).toContain('<img src="/plugins/x/y.png"');
	});

	it('preserves normal markdown formatting', () => {
		const out = renderMarkdown('# Title\n\n**bold** and `code`\n\n- item');
		expect(out).toContain('<h1');
		expect(out).toContain('<strong>bold</strong>');
		expect(out).toContain('<code>code</code>');
		expect(out).toContain('<li>item</li>');
	});
});
