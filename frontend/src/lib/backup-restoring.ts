/**
 * バックアップを復元している間と、復元の結果を読み終えるまでの目印。
 *
 * 復元するとセッションが消えるので、その間の取り直しは 401 になる。そこでログインへ送ると、戻せなかった設定の
 * 案内を読む前に画面が替わる。案内を閉じた後に、サイト設定のページがログインへ送る。
 */
let active = false;

export const backupRestoring = {
	get active(): boolean {
		return active;
	},
	begin(): void {
		active = true;
	},
	end(): void {
		active = false;
	}
};
