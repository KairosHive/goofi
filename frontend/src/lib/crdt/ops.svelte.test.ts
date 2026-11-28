import { describe, expect, it } from 'vitest';
import { applyOps, type Obj } from './ops';

// The replica is a state proxy in the browser, and this file runs on that runtime. A group is
// named by its user, and a name a prototype also answers (`__proto__`, `toString`) is a legal one.
describe('applyOps on a state proxy', () => {
	const seed = (): Obj => JSON.parse('{"nodes":{},"variable_groups":{"system":{"lock":{"config":true}}}}');
	const groups = (doc: Obj): Obj => doc.variable_groups as Obj;

	it.each(['__proto__', 'toString', 'constructor'])('the entry %s is the map\'s own, and never the prototype', (name) => {
		const doc = $state(seed());
		applyOps(doc, [{ op: 'put', path: ['variable_groups', name], value: JSON.parse('{"owner":"me","lock":{"value":true}}') }]);
		expect('owner' in {}, 'no other object took the group\'s fields').toBe(false);
		expect(Object.keys(groups(doc))).toEqual(['system', name]);
		// A put below it lands in the group, leaf by leaf, and a del removes the group alone.
		applyOps(doc, [{ op: 'put', path: ['variable_groups', name, 'lock', 'value'], value: false }]);
		expect('lock' in {}).toBe(false);
		expect(JSON.stringify(groups(doc))).toBe(`{"system":{"lock":{"config":true}},"${name}":{"owner":"me","lock":{"value":false}}}`);
		applyOps(doc, [{ op: 'del', path: ['variable_groups', name] }]);
		expect(Object.keys(groups(doc))).toEqual(['system']);
	});

	it.each(['__proto__', 'toString', 'constructor'])('a put below the absent entry %s makes it', (name) => {
		const doc = $state(seed());
		applyOps(doc, [{ op: 'put', path: ['variable_groups', name, 'lock', 'value'], value: true }]);
		expect(JSON.stringify(groups(doc))).toBe(`{"system":{"lock":{"config":true}},"${name}":{"lock":{"value":true}}}`);
	});

	it.each(['__proto__', 'toString', 'constructor'])('a map put whole that gains %s holds it', (name) => {
		const doc = $state(seed());
		applyOps(doc, [{ op: 'put', path: ['variable_groups'], value: JSON.parse(`{"system":{"lock":{"config":true}},"${name}":{"owner":"me"}}`) }]);
		expect(JSON.stringify(groups(doc))).toBe(`{"system":{"lock":{"config":true}},"${name}":{"owner":"me"}}`);
	});
});
