/** フォルダー・共有の中の相対パス (`/` 区切り) の階層。一番上 (空) なら空。 */
export function pathSegments(path: string): string[] {
	return path.split('/').filter((segment) => segment !== '');
}

/** 相対パスの親のフォルダー。一番上にあるものなら空。 */
export function parentPath(path: string): string {
	return path.slice(0, Math.max(path.lastIndexOf('/'), 0));
}
