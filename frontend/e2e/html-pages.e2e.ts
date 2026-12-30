// フォルダーを HTML ページとして開く。中のスクリプトを WebLAV から切り離すのは、本物のブラウザーの sandbox と CORS と Cookie。
import { createContent, expect, logInAsAdmin, test } from './fixtures';

/** スクリプトを部品に分けて読み、WebLAV の API を読む・ログアウトさせることを試し、結果を見出しに書く。 */
const APP_JS = `
import { name } from './parts/name.js';
const outcome = (promise) => promise.then(() => 'reached', () => 'blocked');
const read = await outcome(fetch('/api/v1/contents', { credentials: 'include' }));
await outcome(fetch('/api/v1/auth/logout', { method: 'POST', mode: 'no-cors', credentials: 'include' }));
let storage = 'reached';
try { localStorage.getItem('x'); } catch { storage = 'blocked'; }
document.querySelector('h1').textContent = name + ' ran, API ' + read + ', storage ' + storage;
`;

test('管理者がフォルダーを HTML ページにすると、新しいタブで開いてスクリプトが動き、中のスクリプトから WebLAV は操作できない', async ({
	page,
	server,
	adminApi,
	makeShare
}) => {
	const share = await makeShare('Trip', {
		'index.html':
			'<!doctype html><title>Trip</title><h1>Not yet</h1><a href="days/first.html">First day</a><script type="module" src="app.js"></script>',
		'app.js': APP_JS,
		'parts/name.js': "export const name = 'Script';",
		'days/first.html': '<!doctype html><title>First</title><h1>The first day</h1>'
	});
	const folder = await createContent(adminApi, {
		type: 'folder',
		title: 'School trip',
		path: share.path,
		visibility: 'authenticated'
	});
	await logInAsAdmin(page);

	await page.goto(`/contents/${folder.id}`);
	await page.getByRole('radio', { name: 'HTML Pages' }).click();
	await page
		.getByRole('form', { name: 'Location and display' })
		.getByRole('button', { name: 'Save' })
		.click();
	await expect(page.getByText('“Location and display” saved.')).toBeVisible();

	await page.goto('/');
	const opening = page.context().waitForEvent('page');
	await page.getByRole('link', { name: 'School trip' }).click();
	const opened = await opening;
	await expect(opened.getByRole('heading', { level: 1 })).toHaveText(
		'Script ran, API blocked, storage blocked'
	);
	await opened.getByRole('link', { name: 'First day' }).click();
	await expect(opened.getByRole('heading', { name: 'The first day' })).toBeVisible();

	// 中のスクリプトが求めたログアウトは断られ、ログインしたまま。
	await expect.poll(() => server.log()).toContain('refused a request from another origin');
	await page.reload();
	await expect(page.getByRole('link', { name: 'School trip' })).toBeVisible();
});
