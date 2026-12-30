/** Descriptor → the inspector control that renders it. The param's TYPE alone decides: the row
 *  wears the same control in every mode, disabled where a source drives it. */
import type { NumParam, ParamDescriptor } from '#lib/api/types.ts';
import { ADSR_SHORT } from '#lib/ui/envelope.ts';

export type ControlKind = 'pulse' | 'numeric' | 'vector' | 'color' | 'envelope' | 'toggle' | 'select' | 'refresh' | 'text' | 'unknown';

export const isNumeric = (d: ParamDescriptor): d is NumParam => d.type === 'num';

/** The faces a list of numbers wears, each with one source for all or one per entry. */
const LISTS: readonly ControlKind[] = ['vector', 'color', 'envelope'];

export function controlKind(descriptor: ParamDescriptor): ControlKind {
	if (isNumeric(descriptor)) {
		if (descriptor.face !== 'plain') return descriptor.face;
		return Array.isArray(descriptor.value) && descriptor.value.length > 1 ? 'vector' : 'numeric';
	}
	switch (descriptor.type) {
		case 'pulse':
			return 'pulse';
		case 'bool':
			return 'toggle';
		case 'string':
			if (descriptor.refreshable) return 'refresh';
			return (descriptor.options?.length ?? 0) > 0 ? 'select' : 'text';
		default:
			return 'unknown';
	}
}

/** What entry `i` of a list is called: a colour's channel, an envelope's stage, else its index. */
export function elementName(descriptor: ParamDescriptor, i: number): string {
	const face = isNumeric(descriptor) ? descriptor.face : 'plain';
	if (face === 'color') return ['R', 'G', 'B', 'A'][i] ?? `[${i}]`;
	if (face === 'envelope') return ADSR_SHORT[i] ?? `[${i}]`;
	return `[${i}]`;
}

/** The parts of one param row, declared in one place from the descriptor and the reader's view.
 *  The markup renders what the plan names and decides nothing of its own. */
export type RowPlan = {
	/** The control on the row's face. A list opened as entries wears a vector's numbers; an
	 * envelope keeps its knobs, over one field per stage. */
	face: ControlKind;
	/** The L/I switch after the face: a list of entries can be read either way. */
	viewSwitch: boolean;
	/** The reader's view where the row has two: individual entries, not one list. */
	individual: boolean;
	/** The face cannot be edited: a source drives the whole, or an entry while the whole is shown. */
	disabled: boolean;
	/** Open: the whole list typed as one. Only a constant whole has a list to type, and an
	 * envelope types it on its face. */
	list: boolean;
	/** Open: one row per entry, each with a source of its own. */
	elements: boolean;
	/** Open: the editor of the expression that drives the whole. The entry view shows the entries only. */
	source: boolean;
	/** Open: the whole's C/E, trigger and MIDI learn. Entry rows stand in for it. */
	foot: boolean;
};

export type RowView = {
	/** The reader opened the list as individual entries. */
	individual: boolean;
	/** The value may take a source; false is a literal alone, with no foot and no entry sources. */
	sources?: boolean;
	/** Each entry may take a source of its own; false is a list with one source for all. */
	entrySources?: boolean;
};

/** Whether the value is a list of numbers: what a drop onto the whole of it must give. */
export const isList = (d: ParamDescriptor): boolean => LISTS.includes(controlKind(d));

export function rowPlan(d: ParamDescriptor, view: RowView): RowPlan {
	const kind = controlKind(d);
	const envelope = kind === 'envelope';
	const sources = view.sources !== false;
	// Entries with a source each; an envelope's fields are a view of its numbers with or without.
	const entries = sources && view.entrySources !== false && LISTS.includes(kind);
	const individual = (entries || envelope) && view.individual;
	const elements = entries && individual;
	const driven = d.mode !== 'constant';
	const anyEntryDriven = (d.elements ?? []).some((e) => e.mode !== 'constant');
	const source = !elements && d.mode === 'expression';
	return {
		face: elements && !envelope ? 'vector' : kind,
		viewSwitch: entries || envelope,
		individual,
		disabled: driven || (entries && anyEntryDriven && (!elements || envelope)),
		list: LISTS.includes(kind) && !envelope && !elements && !source,
		elements,
		source,
		foot: sources && !elements
	};
}
