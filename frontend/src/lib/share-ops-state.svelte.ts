import { client } from '#lib/api/client.ts';
import type { components } from '#lib/api/schema.js';
import { shareDownloadHref, shareZipHref } from '#lib/api/urls.ts';
import type { EntrySelection } from '#lib/entry-selection.svelte.ts';
import { ErrorDialogState } from '#lib/error-dialog-state.svelte.ts';
import { accessAtLeast, type ShareDir, type ShareTarget } from '#lib/share-ops.ts';

type ShareResponse = components['schemas']['ShareResponse'];
type TransferOp = components['schemas']['TransferOp'];

/** 開いているダイアログ。1度に1つだけ開く。 */
export type ShareDialog =
	| { kind: 'upload' }
	| { kind: 'newFolder' }
	| { kind: 'rename'; target: ShareTarget }
	| { kind: 'transfer'; op: TransferOp; targets: ShareTarget[] }
	| { kind: 'delete'; targets: ShareTarget[] }
	| { kind: 'listOnHome'; target: ShareTarget };

/**
 * 共有の中の操作 (→ docs/ui.md「共有の中の画面」) を、共有の画面とフォルダーのコンテンツの画面で同じ部品にするための状態。
 * 画面は、今いる場所と使える共有を渡し、⋮ や「追加」から `open()` する。ダイアログは `share-ops-host.svelte` が出す。
 */
export class ShareOpsState {
	dialog = $state<ShareDialog | null>(null);

	/** 今いる場所。 */
	readonly dir: () => ShareDir;
	/** 見ている人が使える共有。コピー・移動の置き先の候補。 */
	readonly shares: () => ShareResponse[];
	/** 中身が変わった後の画面の更新 (一覧を取り直す)。 */
	readonly onchanged: () => Promise<void>;
	/** いくつか選んで操作するときの選択。操作を始めたら終える。 */
	readonly selection: EntrySelection;
	/** ダウンロードを始められなかった理由。`share-ops-host.svelte` が出す。 */
	readonly errorDialog = new ErrorDialogState();
	#downloading = false;

	constructor(
		dir: () => ShareDir,
		shares: () => ShareResponse[],
		onchanged: () => Promise<void>,
		selection: EntrySelection
	) {
		this.dir = dir;
		this.shares = shares;
		this.onchanged = onchanged;
		this.selection = selection;
	}

	open(dialog: ShareDialog) {
		this.dialog = dialog;
	}

	close() {
		this.dialog = null;
	}

	/**
	 * ダウンロードする。ファイル1つはそのまま、フォルダーかいくつもなら1つの zip にまとめる。
	 * zip は、選んだものを先にサーバーへ渡し、受け取った券の URL をブラウザーに開かせる。
	 */
	async download(targets: ShareTarget[]) {
		const [first] = targets;
		if (first === undefined || this.#downloading) return;
		const { shareId } = this.dir();
		if (targets.length === 1 && !first.isDir) {
			this.#save(shareDownloadHref(shareId, first.path), first.name);
			return;
		}
		this.#downloading = true;
		try {
			const issued = await this.errorDialog.attempt(() =>
				client.POST('/api/v1/shares/{id}/zip', {
					params: { path: { id: shareId } },
					body: { paths: targets.map((target) => target.path) }
				})
			);
			if (issued?.data == null) return;
			this.#save(shareZipHref(shareId, issued.data.ticket), '');
		} finally {
			this.#downloading = false;
		}
	}

	/** `name` が空なら、サーバーが付けた名前で保存する。 */
	#save(href: string, name: string) {
		const link = document.createElement('a');
		link.href = href;
		link.download = name;
		link.click();
		this.selection.stop();
	}

	/** 足せる共有がどこかにあるか。無ければコピーを出さない (置き先を選べないため)。 */
	get copyDestinationExists(): boolean {
		return this.shares().some((share) => accessAtLeast(share.access, 'add'));
	}
}
