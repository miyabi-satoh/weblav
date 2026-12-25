import { describe, expect, it, vi } from 'vitest';

const { get } = vi.hoisted(() => ({ get: vi.fn() }));
vi.mock('#lib/api/client.ts', () => ({ client: { GET: get } }));
vi.mock('$app/paths', () => ({ resolve: (path: string) => `/${path}` }));
// 文言の表は数百のモジュールに分かれていて、ほかのテストと並んで走ると、`vi.resetModules()` の後に
// 読み直すだけでテストの時間切れを越えることがある。ここで確かめるのは文言でなく戻り方なので、置き換える。
vi.mock('#lib/paraglide/messages.js', () => ({ layout_me_fetch_failed: () => 'me fetch failed' }));
vi.mock('#lib/api/errors.ts', () => ({ GENERIC_ERROR_MESSAGE: () => 'generic error' }));

// ほかのテストと並んで走ると、最初の変換 (SvelteKit も含む) だけでテストの時間切れに届くことがあるので、
// 時間を数えない所で一度読んでおく。
await import('./+layout');

const user = { username: 'alice' };

async function load() {
	const { load } = await import('./+layout');
	const event = { route: { id: '/' }, url: new URL('http://localhost/') };
	return (load as unknown as (event: unknown) => Promise<unknown>)(event);
}

describe('root layout load', () => {
	it('keeps the last known user when /auth/me cannot be reached, so the app shell stays', async () => {
		vi.resetModules();
		get.mockResolvedValueOnce({ data: user, response: new Response(null, { status: 200 }) });
		await load();

		get.mockRejectedValueOnce(new TypeError('Failed to fetch'));
		await expect(load()).resolves.toEqual({ user });

		get.mockResolvedValueOnce({ data: undefined, response: new Response(null, { status: 503 }) });
		await expect(load()).resolves.toEqual({ user });
	});

	it('fails when nothing is known yet (the first load)', async () => {
		vi.resetModules();
		get.mockRejectedValueOnce(new TypeError('Failed to fetch'));
		await expect(load()).rejects.toMatchObject({ status: 503 });
	});
});
