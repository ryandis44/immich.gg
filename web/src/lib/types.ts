export interface Permission {
	name: string;
	required: boolean;
	granted: boolean;
	purpose: string;
}

export interface Account {
	key_name: string;
	immich_user: string | null;
	permissions: Permission[];
	albums: { id: string; name: string }[];
	sync: {
		running: boolean;
		pending: boolean;
		synced_at: string | null;
		error: string | null;
		assets: number;
	};
}

export interface Album {
	id: string;
	name: string;
	asset_count: number;
	shared: boolean;
}

export interface Item {
	id: string;
	kind: 'image' | 'video';
	width: number | null;
	height: number | null;
	duration_ms: number | null;
	taken_at: string;
	thumbhash: string | null;
	version: string;
	games: string[];
	title: string | null;
}

export interface Detail extends Item {
	file_name: string;
	mime_type: string | null;
	size_bytes: number | null;
	people: { id: string; name: string }[];
	description: string | null;
	collections: string[];
}

export interface Collection {
	id: string;
	name: string;
	count: number;
	cover_id: string | null;
	cover_version: string | null;
}

export type ArtSource = 'steamgriddb' | 'igdb';

export interface Facets {
	images: number;
	videos: number;
	untagged: number;
	games: {
		name: string;
		count: number;
		videos: number;
		cover_id: string;
		cover_version: string;
		steamgriddb: string | null;
		igdb: string | null;
	}[];
	people: { id: string; name: string; count: number }[];
	years: number[];
	collections: Collection[];
	art_sources: ArtSource[];
}

export const thumbnailUrl = (id: string, version: string, size = 'thumbnail') =>
	`/api/library/assets/${id}/thumbnail?size=${size}&v=${encodeURIComponent(version)}`;

export interface Share {
	id: string;
	asset_id: string | null;
	collection_id: string | null;
	name: string | null;
	cover_id: string | null;
	url: string;
	expires_at: string | null;
	created_at: string;
	expired: boolean;
	unavailable: boolean;
	version: string | null;
	games: string[];
}

export interface SharedItem {
	/** Set for an item of a shared collection. */
	id: string | null;
	kind: 'image' | 'video';
	title: string;
	description: string | null;
	width: number | null;
	height: number | null;
	duration_ms: number | null;
	size_bytes: number | null;
	mime_type: string | null;
	taken_at: string;
	expires_at: string | null;
	games: string[];
}

export interface SharedCollection {
	kind: 'collection';
	title: string;
	expires_at: string | null;
	items: SharedItem[];
}
