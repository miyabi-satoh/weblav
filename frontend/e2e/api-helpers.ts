// e2e とマニュアルの撮影の準備を API で行う。
// 確かめたいのは閲覧・管理の画面の動きなので、準備まで画面で組むと遅く、壊れる箇所も増える。
// `request` はログインした状態の口 (e2e/fixtures.ts の `adminApi`・`page.request` など) を渡し、その状態で呼ぶ。
import type { APIRequestContext } from '@playwright/test';

/** API を呼び、失敗したら例外にする。204 なら `null` を返す。 */
export async function send(
	request: APIRequestContext,
	method: 'get' | 'post' | 'put' | 'delete',
	apiPath: string,
	data?: unknown
): Promise<unknown> {
	const res = await request[method](`/api/v1${apiPath}`, { data });
	if (!res.ok()) {
		throw new Error(
			`${method.toUpperCase()} ${apiPath} が失敗しました (${res.status()}): ${await res.text()}`
		);
	}
	return res.status() === 204 ? null : res.json();
}

/** そのコンテキストでログインする。以降のページの移動もログインした状態になる。 */
export async function logInByApi(
	request: APIRequestContext,
	username: string,
	password: string
): Promise<void> {
	await send(request, 'post', '/auth/login', { username, password });
}

type ContentBody = {
	type: 'link' | 'group' | 'folder' | 'shortcut';
	title?: string;
	description?: string;
	url?: string;
	path?: string;
	visibility?: 'public' | 'authenticated' | 'private' | 'hidden';
	parentId?: number;
};

/** コンテンツを API で登録し、作成時の応答を返す。 */
export async function createContent(
	api: APIRequestContext,
	body: ContentBody
): Promise<Record<string, unknown> & { id: number }> {
	return (await send(api, 'post', '/contents', body)) as Record<string, unknown> & { id: number };
}

/** ユーザーを API で作り、id を返す。`role` の既定は編集者 (`user`)。 */
export async function createUser(
	api: APIRequestContext,
	username: string,
	password: string,
	role: 'admin' | 'user' = 'user'
): Promise<number> {
	return ((await send(api, 'post', '/admin/users', { username, password, role })) as { id: number })
		.id;
}
