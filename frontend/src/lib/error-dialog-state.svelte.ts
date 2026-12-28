import type { ApiResult } from '#lib/api/client.ts';
import { GENERIC_ERROR_MESSAGE, errorMessage, isConfirmationCancelled } from '#lib/api/errors.ts';

/**
 * `ErrorDialog` の開閉と文言。
 *
 * ```svelte
 * <ErrorDialog bind:open={errorDialog.open} message={errorDialog.message} title={errorDialog.title} />
 * ```
 */
export class ErrorDialogState {
	open = $state(false);
	message = $state('');
	/** 省略すると `ErrorDialog` の汎用タイトルになる。画面固有の文言があるときだけ渡す。 */
	title = $state<string | undefined>(undefined);
	#onNotFound: (() => void | Promise<void>) | undefined;

	/**
	 * @param onNotFound 相手が無くなっていた (404) ときの後始末。ほかの端末や OS の側で消した・名前を変えたものが
	 *   一覧に残っていると、同じ失敗を繰り返すので、一覧を取り直すのに使う。
	 */
	constructor(onNotFound?: () => void | Promise<void>) {
		this.#onNotFound = onNotFound;
	}

	/** 終わるのを待たない (待つと、呼び出し側のダイアログが取り直しの間も閉じない)。失敗しても、出した理由を上書きしない。 */
	#cleanUpNotFound() {
		void (async () => this.#onNotFound?.())().catch(() => {});
	}

	show(message: string, title?: string) {
		this.message = message;
		this.title = title;
		this.open = true;
	}

	/** エラー応答の理由を出す。パスワードの確かめ直しをやめたものは出さない (`isConfirmationCancelled`)。 */
	showError(error: unknown, title?: string) {
		if (isConfirmationCancelled(error)) return;
		this.show(errorMessage(error), title);
	}

	/**
	 * 要求を送る。エラー応答と例外は理由をダイアログに出して `null` を返し、
	 * 成功したら応答をそのまま返す。
	 * `onSuccess` は成功したときの後処理 (画面の更新など)。ここで投げた例外も、
	 * 要求の失敗と同じく汎用のエラーとして出す。`title` は、画面固有の文言があるときだけ渡す。
	 */
	async attempt<R extends ApiResult>(
		request: () => Promise<R>,
		onSuccess?: (result: R) => void | Promise<void>,
		title?: string
	): Promise<R | null> {
		try {
			const result = await request();
			if (!result.response.ok) {
				this.showError(result.error, title);
				if (result.response.status === 404) this.#cleanUpNotFound();
				return null;
			}
			await onSuccess?.(result);
			return result;
		} catch {
			this.show(GENERIC_ERROR_MESSAGE(), title);
			return null;
		}
	}
}
