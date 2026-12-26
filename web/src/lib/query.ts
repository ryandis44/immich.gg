export interface Filters {
	game: string;
	untagged: boolean;
	person: string;
	type: '' | 'image' | 'video';
	year: string;
	collection: string;
	order: 'desc' | 'asc';
}

export function readFilters(params: Pick<URLSearchParams, 'get'>): Filters {
	const type = params.get('type');
	return {
		game: params.get('game') ?? '',
		untagged: params.get('untagged') === 'true',
		person: params.get('person') ?? '',
		type: type === 'image' || type === 'video' ? type : '',
		year: /^\d{4}$/.test(params.get('year') ?? '') ? params.get('year')! : '',
		collection: params.get('collection') ?? '',
		order: params.get('order') === 'asc' ? 'asc' : 'desc'
	};
}

/** Only what differs from the defaults, for both the address bar and the API. */
export function writeFilters(filters: Filters): URLSearchParams {
	const params = new URLSearchParams();
	if (filters.game) params.set('game', filters.game);
	if (filters.untagged) params.set('untagged', 'true');
	if (filters.person) params.set('person', filters.person);
	if (filters.type) params.set('type', filters.type);
	if (filters.year) params.set('year', filters.year);
	if (filters.collection) params.set('collection', filters.collection);
	if (filters.order === 'asc') params.set('order', 'asc');
	return params;
}
