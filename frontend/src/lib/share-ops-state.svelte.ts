import { client } from '#lib/api/client.ts';
import type { components } from '#lib/api/schema.js';
import { shareDownloadHref, shareZipHref } from '#lib/api/urls.ts';
import { startDownload } from '#lib/download.ts';
import type { EntrySelection } from '#lib/entry-selection.svelte.ts';
import { ErrorDialogState } from '#lib/error-dialog-state.svelte.ts';
import { canAddTo, type ShareDir, type ShareTarget } from '#lib/share-ops.ts';

type ShareResponse = components['schemas']['ShareResponse'];
type TransferOp = components['schemas']['TransferOp'];

/** 開いているダイアログ。1度に1つだけ開く。 */
type ShareDialog =
	/** `files` は一覧に落とされたもの。選び終えた状態で開く。 */
	| { kind: 'upload'; files?: FileList }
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
	/** ダウンロードや移動・コピーを始められなかった理由。`share-ops-host.svelte` が出す。 */
	readonly errorDialog = new ErrorDialogState(() => this.onchanged());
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
	 * ファイル1つも、先に開けることを確かめる。ブラウザーに任せてから断られると、エラーの画面の HTML を
	 * そのファイルの名前で保存するブラウザーがあり、元のファイルが壊れたように見えるため。
	 */
	async download(targets: ShareTarget[]) {
		const [first] = targets;
		if (first === undefined || this.#downloading) return;
		const { shareId } = this.dir();
		this.#downloading = true;
		try {
			if (targets.length === 1 && !first.isDir) {
				if (await this.#canDownload(shareId, first.path)) {
					this.#save(shareDownloadHref(shareId, first.path), first.name);
				}
				return;
			}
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

	/** ファイルを開けるか。開けなければ理由を出す。 */
	async #canDownload(shareId: number, path: string): Promise<boolean> {
		const opened = await this.errorDialog.attempt(() =>
			client.GET('/api/v1/shares/{id}/download', {
				params: { path: { id: shareId }, query: { path } },
				parseAs: 'stream'
			})
		);
		if (opened === null) return false;
		// 確かめるのは応答の頭だけなので、中身は受け取らずに切る。HEAD は、断られた理由が本文で届かないので使わない。
		await opened.response.body?.cancel();
		return true;
	}

	#save(href: string, name: string) {
		startDownload(href, name);
		this.selection.stop();
	}

	/** 足せる共有がどこかにあるか。無ければコピーを出さない (置き先を選べないため)。 */
	get copyDestinationExists(): boolean {
		return this.shares().some((share) => canAddTo(share.access));
	}
}
