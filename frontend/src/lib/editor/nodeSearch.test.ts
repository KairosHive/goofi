import { describe, it, expect } from 'vitest';
import {
	ALL_TAB,
	CUSTOM_TAB,
	VST_TAB,
	byTab,
	openingTab,
	paletteTabs,
	rankNodeTypes
} from './nodeSearch';
import type { NodeTypeInfo } from '#lib/api/control.ts';
import { typeInfo } from '#lib/test/typeInfo.ts';

const node = (type: string, tags: NodeTypeInfo['tags'], doc = '') =>
	typeInfo({ type, tags, doc });

const order = (types: NodeTypeInfo[], q: string): string[] =>
	rankNodeTypes(types, q).map((t) => t.type);

describe('rankNodeTypes', () => {
	it('ranks name matches above a docstring-only match (the "osc" case)', () => {
		const types = [
			node('Kuramoto', [], 'Coupled Kuramoto oscillators producing phase signals.'),
			node('Oscillator', [], 'Generate a periodic waveform.'),
			node('OSCOut', [], 'Send values over Open Sound Control.')
		];
		const result = order(types, 'osc');
		// Both name hits come before the doc-only hit.
		expect(result.indexOf('Oscillator')).toBeLessThan(result.indexOf('Kuramoto'));
		expect(result.indexOf('OSCOut')).toBeLessThan(result.indexOf('Kuramoto'));
		expect(result[result.length - 1]).toBe('Kuramoto');
	});

	it('orders prefix > word-start > plain substring within the name', () => {
		// Synthetic names isolate each tier (real CamelCase makes most inner
		// capitals word starts, so they rarely fall to the substring tier):
		//   abcdef  → prefix          (starts with "abc")
		//   x_abc   → word start      ("abc" begins after the "_" separator)
		//   xabcx   → plain substring ("abc" buried in a lowercase run)
		const types = [node('xabcx', [], ''), node('x_abc', [], ''), node('abcdef', [], '')];
		expect(order(types, 'abc')).toEqual(['abcdef', 'x_abc', 'xabcx']);
	});

	it('ranks a tag match above a docstring-only match', () => {
		const types = [
			node('Foo', [], 'an eeg helper'), // doc has "eeg"
			node('Bar', ['eeg'], 'does things') // tagged "eeg"
		];
		expect(order(types, 'eeg')).toEqual(['Bar', 'Foo']);
	});

	it('ranks on the bare name, and the engine matches nothing', () => {
		const types = [
			node('signal:Filter', [], ''),
			node('audio:FilterB', [], ''),
			node('signal:FilterA', [], '')
		];
		// Exact bare name first, then the two prefixes alphabetically — the engine decides no tier,
		// no match position and no tie.
		expect(order(types, 'filter')).toEqual(['signal:Filter', 'signal:FilterA', 'audio:FilterB']);
		// The engine names a palette tab, never a node.
		expect(order(types, 'signal')).toEqual([]);
	});

	it('drops non-matches and keeps an empty query untouched', () => {
		const types = [node('Oscillator', [], ''), node('Buffer', [], '')];
		expect(order(types, 'osc')).toEqual(['Oscillator']);
		expect(order(types, '   ')).toEqual(['Oscillator', 'Buffer']); // whitespace == empty
	});
});

describe('search reaches the tree a node came from', () => {
	it('ranks the tree under the name and over a docstring', () => {
		const local = typeInfo({ type: 'signal:Local', source: 'patch' });
		const documented = typeInfo({ type: 'signal:Documented', doc: 'applies a patch of noise' });
		const named = typeInfo({ type: 'signal:PatchBay' });
		expect(order([documented, local], 'patch')).toEqual(['signal:Local', 'signal:Documented']);
		expect(order([local, named], 'patch')).toEqual(['signal:PatchBay', 'signal:Local']);
	});
});

describe('the palette tab', () => {
	const reverb = typeInfo({ type: 'audio:Reverb', source: 'plugin' });
	const mine = typeInfo({ type: 'signal:MyThing', source: 'custom' });
	const theirs = typeInfo({ type: 'graphics:Doodle', source: 'patch' });
	const types = [
		node('signal:Lsl', ['input', 'eeg']),
		node('audio:Osc', ['generator']),
		reverb,
		mine,
		theirs,
		node('signal:Filter', ['transform']),
		node('InArray', [])
	];

	it('lists `all` first, every engine once, then the ones no engine claims', () => {
		expect(paletteTabs(types)).toEqual([ALL_TAB, 'signal', 'audio', CUSTOM_TAB, VST_TAB]);
		expect(paletteTabs([node('signal:Lsl', [])])).toEqual([ALL_TAB, 'signal']);
	});

	// A plugin's engine IS audio, so without this the two tabs would list it twice.
	it('partitions the audio types: a plugin is under vst and nowhere else', () => {
		expect(byTab(types, 'audio').map((t) => t.type)).toEqual(['audio:Osc']);
		expect(byTab(types, VST_TAB).map((t) => t.type)).toEqual(['audio:Reverb']);
	});
});

describe('the tab a fresh add-menu opens on', () => {
	it('follows the engine of the node a slot click seeded it from', () => {
		expect(openingTab('audio:Osc', ALL_TAB)).toBe('audio');
		expect(openingTab('graphics:Noise', 'audio')).toBe('graphics');
	});
});
