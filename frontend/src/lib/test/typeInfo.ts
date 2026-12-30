import type { NodeTypeDecl } from '#lib/api/control.ts';

/** A type's declaration with every field the client reads, overridden where a test cares. */
export function typeInfo(over: Partial<NodeTypeDecl> = {}): NodeTypeDecl {
	return {
		type: 'Thing',
		tags: [],
		doc: '',
		available: true,
		source: 'builtin',
		missing_deps: [],
		input_slots: {},
		output_slots: {},
		params: {},
		...over
	};
}
