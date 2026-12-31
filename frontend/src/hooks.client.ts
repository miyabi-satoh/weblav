import type { HandleClientError } from '@sveltejs/kit/hooks';
import { noResponseMessage } from '#lib/api/errors.ts';

/** 画面のコードを取れなかったときの例外の文。順に Chrome、Firefox、Safari、Vite (画面の CSS)。 */
const CODE_NOT_LOADED =
	/Failed to fetch dynamically imported module|error loading dynamically imported module|Importing a module script failed|Unable to preload CSS/;

/**
 * 初めて開く画面はコードもサーバーから取るので、応答がないと、load の前にここへ来る。
 * サーバーが動いていてコードだけが無い (WebLAV を更新した) ときは、SvelteKit がページを読み込み直すので、ここには来ない。
 *
 * ADR: サーバーが応答するかをここで問い合わせない。先読みの失敗でもここに来て、答えを待つ間に
 * リンクを押すと、SvelteKit は画面を移らず、エラーも出さないため。
 */
export const handleError: HandleClientError = ({ kind, error }) => {
	if (kind !== 'unknown') return;
	// この関数を置くと、SvelteKit の既定のコンソールへの記録が無くなるため。
	console.error(error);
	if (error instanceof Error && CODE_NOT_LOADED.test(error.message)) {
		return { status: 503, message: noResponseMessage() };
	}
};
