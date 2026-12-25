import type { Field } from './api';

export function groupFields(fields: Field[]): [string, Field[]][] {
	return [...Map.groupBy(fields, (field) => field.group)];
}

export function initialValues(fields: Field[]): Record<string, string> {
	return Object.fromEntries(fields.map((field) => [field.key, field.value]));
}

/** Everything the user may edit; the server works out what actually changed. */
export function submission(
	fields: Field[],
	values: Record<string, string>
): Record<string, string> {
	return Object.fromEntries(
		fields.filter((field) => !field.locked).map((field) => [field.key, values[field.key] ?? ''])
	);
}
