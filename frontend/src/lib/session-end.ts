import { nowPlaying } from '#lib/now-playing.svelte.ts';
import { shareJobs } from '#lib/share-jobs.svelte.ts';

/** ログアウトやアカウントの削除でログインが切れた後に、画面を移っても続く処理を止める。 */
export function stopSessionActivities(): void {
	// 認証が必要な音声が、共有端末で次の利用者に画面を渡した後も再生・表示され続けないようにする。
	nowPlaying.stop();
	// 共有のコピーや移動の進み具合も追うのをやめる。追い続けると、読み直すたびに 401 でログイン画面へ送られるため。
	shareJobs.clear();
}
