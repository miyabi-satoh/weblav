// 撮影に使うファイルの更新日をそろえる。一覧に更新日が出るので、撮るたびに変えないため。
import { readdirSync, utimesSync } from 'node:fs';
import path from 'node:path';

/** `dir` の中の全部の更新日を `mtime` にする。`dir` そのものは変えない。 */
export function setMtimes(dir: string, mtime: Date): void {
	for (const entry of readdirSync(dir, { withFileTypes: true })) {
		const entryPath = path.join(dir, entry.name);
		if (entry.isDirectory()) setMtimes(entryPath, mtime);
		utimesSync(entryPath, mtime, mtime);
	}
}
