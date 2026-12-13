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
