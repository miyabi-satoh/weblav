import { redirect } from '@sveltejs/kit';
import { resolve } from '$app/paths';
import { isApiTarget, isHtmlPagesTarget, safeRedirectTarget } from '#lib/auth.ts';
import type { PageLoad } from './$types';

/**
 * ログイン済みでこのページを開いたときは、フォームを見せずに行き先へ送る。
 *
 * ヘッダーはログイン済みならログインリンクを出さないため、ここへ来るのは
 * ブックマークか直接入力に限られる。それでもフォームがそのまま出ると
 * 「ログアウトされたのか」と考えさせてしまう。ログイン済みを認証ページから
 * 追い出すのは一般的な作法でもある。
 *
 * 行き先は `?redirect=` があればそこ、無ければトップ。値の検証は
 * `safeRedirectTarget` に任せる (オープンリダイレクト対策)。
 * ログイン成功後の遷移 (`+page.svelte`) と同じ規則。
 */
export const load: PageLoad = async ({ parent, url }) => {
	const { user } = await parent();
	if (user === null) return {};

	const target = safeRedirectTarget(url.searchParams.get('redirect'));
	// メールやほかのサイトのリンクから HTML ページを開くと、`SameSite=Strict` の Cookie が付かず、ログイン済みでも
	// ここへ来る。このページから開き直せば Cookie が付く。サーバーが転送するので `redirect()` では送れない。
	// アドレスの `#…` は `?redirect=` に入らず、転送されてきたこのページのアドレスに付いている。
	if (target !== null && isHtmlPagesTarget(target)) {
		window.location.replace(target + window.location.hash);
		return {};
	}
	// トップへ落とす場合:
	// - 戻り先が無い
	// - このページ自身。そこへ送ってもまたここへ戻り、`?redirect=` が落ちるまで
	//   余分に遷移するだけ (無限には続かない)
	// - API のパス。SvelteKit のルートではないので `redirect()` では送れない。
	//   ログイン済みならファイルは開き直せるので、ここで凝らない
	//   (ログインの成功後は `+page.svelte` がブラウザーに開かせる)
	if (
		target === null ||
		isApiTarget(target) ||
		new URL(target, url.origin).pathname === url.pathname
	) {
		redirect(307, resolve('/'));
	}
	// `target` はブラウザーのURLから取った実パスであり、route id ではないため
	// `resolve()` は通さない。
	redirect(307, target);
};
