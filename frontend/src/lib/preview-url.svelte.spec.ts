import { afterEach, expect, it, vi } from 'vitest';
import { URL_WRITE_DELAY_MS } from './href.ts';
import { previewLeaving, previewShown } from './preview-url.svelte.ts';

const { pushState, replaceState } = vi.hoisted(() => ({
	pushState: vi.fn(),
	replaceState: vi.fn()
}));
vi.mock('$app/navigation', () => ({ pushState, replaceState }));
vi.mock('$app/state', () => ({
	page: { state: {}, url: new URL('http://localhost/contents/1') }
}));

afterEach(() => {
	previewLeaving({ willUnload: false });
	vi.useRealTimers();
	pushState.mockReset();
	replaceState.mockReset();
});

it('一覧にないファイルへ移っても、リンクのあったファイルの preview を残す', async () => {
	vi.useFakeTimers();
	previewShown('README.md');
	expect(pushState).toHaveBeenCalledTimes(1);

	previewShown(null);
	await vi.advanceTimersByTimeAsync(URL_WRITE_DELAY_MS);
	expect(replaceState).not.toHaveBeenCalled();

	previewShown('b.md');
	await vi.advanceTimersByTimeAsync(URL_WRITE_DELAY_MS);
	expect(replaceState).toHaveBeenCalledTimes(1);
	expect(replaceState.mock.calls[0][0]).toContain('preview=b.md');
});
