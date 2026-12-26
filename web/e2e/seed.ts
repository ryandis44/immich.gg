export const immich = process.env.E2E_IMMICH_URL ?? 'http://localhost:2283';

/** API keys made by the seed step for the tests that follow it. */
export const seedFile = new URL('./.seed.json', import.meta.url);
