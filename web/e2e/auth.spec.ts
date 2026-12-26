import { expect, test, type Page } from '@playwright/test';

const password = process.env.DEMO_PASSWORD ?? 'demo';
const keycloak = 'http://localhost:8081';

async function signIn(page: Page, username: string) {
	await page.goto('/');
	await page.getByRole('link', { name: 'Sign in' }).click();
	await page.locator('#username').fill(username);
	await page.locator('#password').fill(password);
	await page.locator('#kc-login').click();
}

test('an administrator can sign in, see settings and sign out', async ({ page }) => {
	await signIn(page, 'admin');
	await expect(page.getByTestId('role')).toHaveText('admin');

	await page.getByRole('link', { name: 'Settings' }).click();
	await expect(page.locator('input[name="KEYCLOAK_REALM"]')).toHaveValue('immichgg');
	await expect(page.locator('input[name="KEYCLOAK_CLIENT_SECRET"]')).toHaveValue('');
	await page.getByRole('button', { name: 'Save' }).click();
	await expect(page.getByRole('status')).toHaveText('Settings saved.');

	await page.getByRole('button', { name: 'Sign out' }).click();
	await expect(page.getByRole('link', { name: 'Sign in' })).toBeVisible();
	// The Keycloak session ended too: signing in asks for the password again.
	await page.getByRole('link', { name: 'Sign in' }).click();
	await expect(page.locator('#password')).toBeVisible();
});

test('a user gets in without administrator features', async ({ page }) => {
	await signIn(page, 'user');
	await expect(page.getByTestId('role')).toHaveText('user');
	await expect(page.getByRole('link', { name: 'Settings' })).toHaveCount(0);
	await page.goto('/settings');
	await expect(page.getByText('Only administrators can change settings.')).toBeVisible();
});

test('ending the session in Keycloak signs the browser out at once', async ({ page, request }) => {
	await signIn(page, 'user');
	await expect(page.getByTestId('role')).toHaveText('user');

	const token = await request.post(`${keycloak}/realms/master/protocol/openid-connect/token`, {
		form: {
			client_id: 'admin-cli',
			grant_type: 'password',
			username: 'admin',
			password: process.env.KEYCLOAK_ADMIN_PASSWORD ?? 'admin'
		}
	});
	const headers = { authorization: `Bearer ${(await token.json()).access_token}` };
	const admin = `${keycloak}/admin/realms/immichgg/users`;
	const [user] = await (await request.get(`${admin}?username=user&exact=true`, { headers })).json();
	expect((await request.post(`${admin}/${user.id}/logout`, { headers })).ok()).toBe(true);

	// The access token is still fresh, so only Keycloak's back-channel call can have done this.
	await page.reload();
	await expect(page.getByRole('link', { name: 'Sign in' })).toBeVisible();
});

test('an account without a role is refused', async ({ page }) => {
	await signIn(page, 'norole');
	await expect(page).toHaveURL(/\/denied\?reason=no_role$/);
	await expect(page.getByText('has not been given access')).toBeVisible();
	await page.getByRole('button', { name: 'Use a different account' }).click();
	// Keycloak asks for confirmation when signing out without a session here.
	await page.locator('#kc-logout').click();
	await expect(page.getByRole('link', { name: 'Sign in' })).toBeVisible();
});
