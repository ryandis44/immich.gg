import { expect, type Page } from '@playwright/test';
import { readFileSync } from 'node:fs';
import { seedFile } from './seed';

export const seedKeys = (): { full: string; weak: string } =>
	JSON.parse(readFileSync(seedFile, 'utf8'));

export async function signIn(page: Page) {
	await page.goto('/');
	await page.getByRole('link', { name: 'Sign in' }).click();
	await page.locator('#username').fill('admin');
	await page.locator('#password').fill(process.env.DEMO_PASSWORD ?? 'demo');
	await page.locator('#kc-login').click();
	await expect(page.getByRole('button', { name: 'Sign out' })).toBeVisible();
}
