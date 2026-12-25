import { describe, expect, it } from 'vitest';
import type { Field } from './api';
import { groupFields, initialValues, submission } from './settings';

const field = (key: string, group: string, extra: Partial<Field> = {}): Field => ({
	key,
	group,
	kind: 'text',
	required: false,
	label: key,
	help: '',
	value: '',
	is_set: false,
	locked: false,
	...extra
});

const fields = [
	field('A', 'Keycloak', { value: 'a' }),
	field('B', 'Valkey', { locked: true, value: 'b' }),
	field('C', 'Keycloak', { kind: 'secret', is_set: true })
];

describe('settings', () => {
	it('groups in order of first appearance', () => {
		expect(groupFields(fields).map(([group, f]) => [group, f.map((x) => x.key)])).toEqual([
			['Keycloak', ['A', 'C']],
			['Valkey', ['B']]
		]);
	});

	it('never submits locked fields', () => {
		expect(submission(fields, initialValues(fields))).toEqual({ A: 'a', C: '' });
	});
});
