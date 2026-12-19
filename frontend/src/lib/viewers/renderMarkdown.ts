import { Marked, type Tokens } from 'marked';

// Node strings are untrusted: `marked` itself is hardened, since DOMPurify needs a DOM.

/**
 * A URL as a browser reads it: it drops tabs and newlines anywhere and the C0 controls and spaces
 * around it, so `java\tscript:` is `javascript:`. The scheme is judged on this.
 */
function asBrowserReads(href: string): string {
	// eslint-disable-next-line no-control-regex
	return href.replace(/[\t\n\r]/g, '').replace(/^[\u0000-\u0020]+|[\u0000-\u0020]+$/g, '');
}

/** The scheme a URL names, lower-cased, or null for a relative one. */
function schemeOf(href: string): string | null {
	const m = /^([a-z][a-z0-9+.-]*):/i.exec(asBrowserReads(href));
	return m ? m[1].toLowerCase() : null;
}

/** A link goes where a link goes: the web, mail, or somewhere in this app. Nothing that runs. */
function safeLink(href: string): boolean {
	const scheme = schemeOf(href);
	return scheme === null || scheme === 'http' || scheme === 'https' || scheme === 'mailto';
}

/** An image loads from this app alone: a remote one would tell another site who is looking. */
function safeImage(href: string): boolean {
	const read = asBrowserReads(href);
	return schemeOf(read) === null && !read.startsWith('//') && !read.startsWith('\\');
}

function escapeHtml(s: string): string {
	return s
		.replace(/&/g, '&amp;')
		.replace(/</g, '&lt;')
		.replace(/>/g, '&gt;')
		.replace(/"/g, '&quot;')
		.replace(/'/g, '&#39;');
}

const md = new Marked();
md.use({
	renderer: {
		html({ text }: Tokens.HTML | Tokens.Tag): string {
			return escapeHtml(text);
		},
		link(token: Tokens.Link): string {
			const inner = this.parser.parseInline(token.tokens);
			if (!safeLink(token.href)) {
				return inner;
			}
			const title = token.title ? ` title="${escapeHtml(token.title)}"` : '';
			return `<a href="${escapeHtml(token.href)}"${title} rel="noopener noreferrer">${inner}</a>`;
		},
		image(token: Tokens.Image): string {
			if (!safeImage(token.href)) {
				return escapeHtml(token.text);
			}
			const title = token.title ? ` title="${escapeHtml(token.title)}"` : '';
			return `<img src="${escapeHtml(token.href)}" alt="${escapeHtml(token.text)}"${title}>`;
		}
	}
});

/** Render node-sourced markdown to sanitized HTML (pure; no DOM required). */
export function renderMarkdown(text: string): string {
	return md.parse(text, { async: false }) as string;
}
