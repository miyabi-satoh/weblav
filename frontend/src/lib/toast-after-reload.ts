/**
 * ページごと読み込み直した後に出すトースト。アプリのウィンドウは、ログインが要る画面へ移るとページごと読み込んで
 * ログインし直すので (→ docs/architecture.md「アプリのウィンドウ」)、その前に出したトーストは見えないまま消える。
 */

import { toast } from 'svelte-sonner';

const KEY = 'weblav-toast-after-reload';

/** `message` を、次にページを読み込んだときに出す。`sessionStorage` を使えなければ出さない。 */
export function keepToastForReload(message: string): void {
	try {
		sessionStorage.setItem(KEY, message);
	} catch {
		// 知らせが出ないだけで、操作は済んでいる。
	}
}

/** 預けたトーストがあれば出す。ページを読み込んだときに1回呼ぶ。 */
export function showKeptToast(): void {
	try {
		const message = sessionStorage.getItem(KEY);
		if (message === null) return;
		sessionStorage.removeItem(KEY);
		toast.success(message);
	} catch {
		// 上と同じ。
	}
}
