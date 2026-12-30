import { afterEach, describe, expect, it, vi } from 'vitest';
import { load } from './+page';

async function loadFor(target: string) {
	const url = new URL('http://localhost/login');
	url.searchParams.set('redirect', target);
	return (load as unknown as (event: unknown) => Promise<unknown>)({
		url,
		parent: async () => ({ user: { id: 1, role: 'admin' } })
	});
}

afterEach(() => vi.unstubAllGlobals());

describe('ログイン画面の読み込み', () => {
	it('ログイン済みなら指定した画面へ送る', async () => {
		await expect(loadFor('/admin/contents')).rejects.toMatchObject({
			status: 307,
			location: '/admin/contents'
		});
	});

	it('戻り先が HTML ページなら、アドレスの #… を付けてブラウザーに開かせる', async () => {
		const replace = vi.fn();
		vi.stubGlobal('window', { location: { hash: '#day2', replace } });
		await loadFor('/html/5/app.html');
		expect(replace).toHaveBeenCalledWith('/html/5/app.html#day2');
	});

	it('戻り先がログイン画面自身ならホームへ送る', async () => {
		await expect(loadFor('/login')).rejects.toMatchObject({ status: 307, location: '/' });
	});

	it('戻り先が API ならホームへ送る', async () => {
		await expect(loadFor('/api/v1/contents/1/download')).rejects.toMatchObject({
			status: 307,
			location: '/'
		});
	});
});
