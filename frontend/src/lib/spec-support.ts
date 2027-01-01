/** 画面のテスト (`*.svelte.spec.ts`) で共有する補助。2つ以上のファイルで使うものだけを置く。 */
import { onTestFinished, vi, type Mock } from 'vitest';
import { page } from 'vitest/browser';

/** id で取る欄。必須の印の付いたラベルは、文言だけでは引けないため。 */
export function field(id: string) {
	return page.elementLocator(document.getElementById(id) as HTMLElement);
}

/** API の成功の応答。 */
export function ok<T>(data: T, status = 200) {
	return { data, response: new Response(null, { status }) };
}

/** API のエラーの応答。 */
export function failure(status: number, code: string) {
	return { error: { error: { code, message: '' } }, response: new Response(null, { status }) };
}

/** 解決した Promise の続きと、画面の書き換えが終わるまで待つ。 */
export function settle(): Promise<void> {
	return new Promise((resolve) => setTimeout(resolve));
}

/** テストの間だけ画面の大きさを変える。後のテストに残さない。 */
export async function useViewport(width: number, height: number) {
	const original = { width: window.innerWidth, height: window.innerHeight };
	onTestFinished(() => page.viewport(original.width, original.height));
	await page.viewport(width, height);
}

/** `beforeNavigate` に渡された関数を、リンクで `to` へ移るときの引数で呼ぶ。返すのは、移動を止めるときに呼ばれる関数。 */
export function navigateAway(
	beforeNavigate: Mock,
	to = new URL('http://localhost/'),
	cancel = vi.fn()
) {
	beforeNavigate.mock.calls[0][0]({ type: 'link', to: { url: to }, cancel });
	return cancel;
}
