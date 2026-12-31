// ADR: ブラウザーで流す (名前を .svelte.spec.ts にする)。ページの link と読み込みの記録を見るため。
import { afterEach, expect, it, vi } from 'vitest';
import { serverResponds } from '#lib/api/server-responds.ts';
import { reloadPage } from './reload-page';

vi.mock('#lib/api/server-responds.ts', () => ({ serverResponds: vi.fn() }));

const FAILED = `${location.origin}/_app/immutable/chunks/failed.js`;

/** 取れなかったファイルの link を置く。`rel` は、ブラウザーが実際に取りに行かない値にする。 */
function addLink(href: string) {
	const link = document.createElement('link');
	link.rel = 'x-test';
	link.href = href;
	document.head.append(link);
}

afterEach(() => {
	document.querySelectorAll('link[rel="x-test"]').forEach((link) => link.remove());
	vi.restoreAllMocks();
});

it('取れなかった画面のファイルを、キャッシュを通さずに取り直してから読み込み直す', async () => {
	vi.mocked(serverResponds).mockResolvedValue(true);
	addLink(FAILED);
	addLink(`${location.origin}/favicon-test.svg`);
	const order: string[] = [];
	const fetched = vi.spyOn(window, 'fetch').mockImplementation(async (url) => {
		order.push(String(url));
		return new Response('');
	});

	await reloadPage(() => order.push('reload'));

	expect(order).toEqual([FAILED, 'reload']);
	expect(fetched.mock.calls[0][1]).toMatchObject({ cache: 'reload' });
});

it('取り直しに失敗しても、読み込み直す', async () => {
	vi.mocked(serverResponds).mockResolvedValue(true);
	addLink(FAILED);
	vi.spyOn(window, 'fetch').mockRejectedValue(new TypeError('Load failed'));
	const reload = vi.fn();

	await reloadPage(reload);

	expect(reload).toHaveBeenCalledOnce();
});

it('まだつながらなければ、読み込み直さない', async () => {
	vi.mocked(serverResponds).mockResolvedValue(false);
	const reload = vi.fn();

	await reloadPage(reload);

	expect(reload).not.toHaveBeenCalled();
});
