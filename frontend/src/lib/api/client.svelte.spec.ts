// ADR: ブラウザーで流す (名前を .svelte.spec.ts にする)。client は相対のパスで要求を作るので、Node では URL にならないため。
import { afterEach, expect, it, vi } from 'vitest';
import { goto } from '$app/navigation';
import { backupRestoring } from '#lib/backup-restoring.ts';
import { client } from './client';
import { NoResponseError } from './errors';

const { request } = vi.hoisted(() => ({ request: vi.fn() }));
vi.mock('$app/navigation', () => ({ goto: vi.fn() }));
vi.mock('$app/state', () => ({ navigating: { to: null } }));
vi.mock('$app/paths', () => ({ resolve: (path: string) => path }));
vi.mock('#lib/password-confirmation.svelte.ts', () => ({ passwordConfirmation: { request } }));

const required = () =>
	Response.json(
		{ error: { code: 'password_confirmation_required', message: '' } },
		{ status: 403 }
	);

afterEach(() => {
	request.mockReset();
	vi.mocked(goto).mockReset();
	backupRestoring.end();
	vi.restoreAllMocks();
});

/** 最初の要求は `first` で受け、送り直しは client が呼ぶ fetch (ページの fetch) で受ける */
function putUsername(first: Response, retried?: Response) {
	const retry = vi
		.spyOn(globalThis, 'fetch')
		.mockResolvedValue(retried ?? new Response(null, { status: 500 }));
	const sent = vi.fn<(input: Request) => Promise<Response>>().mockResolvedValue(first);
	const result = client.PUT('/api/v1/auth/username', {
		body: { username: 'bob' },
		fetch: sent
	});
	return { result, sent, retry };
}

it('確かめ直しが要ると返されたら、パスワードを聞いてから同じ要求を一度だけ送り直す', async () => {
	request.mockResolvedValue(true);
	const { result, sent, retry } = putUsername(required(), new Response(null, { status: 204 }));
	const { response } = await result;
	expect(response.status).toBe(204);
	expect(request).toHaveBeenCalledOnce();
	expect(retry).toHaveBeenCalledOnce();
	const first = sent.mock.calls[0][0];
	const again = retry.mock.calls[0][0] as Request;
	expect(again.url).toBe(first.url);
	expect(again.method).toBe('PUT');
	expect(await again.json()).toEqual({ username: 'bob' });
});

it('確かめ直しをやめたら送り直さず、断られた応答をそのまま返す', async () => {
	request.mockResolvedValue(false);
	const { result, retry } = putUsername(required());
	const { response } = await result;
	expect(response.status).toBe(403);
	expect(retry).not.toHaveBeenCalled();
});

it('送り直しもまた断られたら、もう一度は聞かずにその応答を返す', async () => {
	request.mockResolvedValue(true);
	const again = required();
	const { result, retry } = putUsername(required(), again);
	const { response } = await result;
	expect(response).toBe(again);
	expect(request).toHaveBeenCalledOnce();
	expect(retry).toHaveBeenCalledOnce();
});

it('応答がなければ、応答がなかったと分かる例外を投げる', async () => {
	const sent = vi.fn().mockRejectedValue(new TypeError('Failed to fetch'));
	await expect(client.GET('/api/v1/health', { fetch: sent })).rejects.toThrow(NoResponseError);
});

it('確かめ直した後の送り直しに応答がないときも、同じ例外を投げる', async () => {
	request.mockResolvedValue(true);
	const { result, retry } = putUsername(required());
	retry.mockReset().mockRejectedValue(new TypeError('Failed to fetch'));
	await expect(result).rejects.toThrow(NoResponseError);
});

it('自分で中断した要求は、応答がなかったことにしない', async () => {
	const controller = new AbortController();
	const aborted = new DOMException('aborted', 'AbortError');
	const sent = vi.fn(async () => {
		controller.abort();
		throw aborted;
	});
	await expect(
		client.GET('/api/v1/health', { fetch: sent, signal: controller.signal })
	).rejects.toBe(aborted);
});

it('ファイルを送る要求の失敗は、サーバーが応答しないときだけ、応答がなかったことにする', async () => {
	const failure = new TypeError('Failed to fetch');
	const probe = vi.spyOn(globalThis, 'fetch');
	const body = new FormData();
	body.append('file', new File(['zip'], 'backup.zip'));
	const send = () =>
		client.POST('/api/v1/admin/backup/restore/stage', {
			body: body as never,
			fetch: vi.fn().mockRejectedValue(failure)
		});

	probe.mockResolvedValueOnce(new Response());
	await expect(send()).rejects.toBe(failure);
	probe.mockRejectedValueOnce(failure);
	await expect(send()).rejects.toThrow(NoResponseError);
});

it('ログインが切れていればログインへ送るが、復元している間の読むだけの要求では送らない', async () => {
	const expired = () =>
		vi
			.fn()
			.mockResolvedValue(
				Response.json({ error: { code: 'unauthorized', message: '' } }, { status: 401 })
			);

	backupRestoring.begin();
	await client.GET('/api/v1/app/settings', { fetch: expired() });
	expect(goto).not.toHaveBeenCalled();
	// 復元の要求そのものの 401 は、始める前にログインが切れていたとき。
	await client.POST('/api/v1/admin/backup/restore', { body: { id: 'a' }, fetch: expired() });
	expect(goto).toHaveBeenCalledOnce();

	backupRestoring.end();
	await client.GET('/api/v1/app/settings', { fetch: expired() });
	expect(goto).toHaveBeenCalledTimes(2);
});
