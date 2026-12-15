import { client } from '#lib/api/client.ts';
import type { ErrorDialogState } from '#lib/error-dialog-state.svelte.ts';
import { fetchSharedFolderPresence } from '#lib/shared-folders.ts';

/** コンテンツの追加窓が使う一覧と共有の有無を、窓を開くときに取る。 */
export async function fetchContentDialogData(errorDialog: ErrorDialogState) {
	const [result, hasSharedFolders] = await Promise.all([
		errorDialog.attempt(() => client.GET('/api/v1/contents/manage')),
		fetchSharedFolderPresence()
	]);
	return result?.data ? { contents: result.data, hasSharedFolders } : undefined;
}
